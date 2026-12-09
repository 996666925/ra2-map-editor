using System.Diagnostics;
using System.Numerics;
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;
using MathNet.Numerics.IntegralTransforms;
using NAudio.CoreAudioApi;
using NAudio.Wave;
using static V;

// Device/QPC timestamps are retained per WASAPI packet, including discontinuities.
// Inactive device intervals are not silently filled into the recorded sample timeline.
sealed class Loopback : IDisposable
{
    readonly CancellationTokenSource stop = new();
    readonly ManualResetEventSlim ready = new();
    readonly Thread thread;
    readonly MemoryStream data = new();
    Exception? error;
    public string Device { get; private set; } = "";
    public int Rate { get; private set; }
    public int Channels { get; private set; }
    public JsonArray Packets { get; } = new();
    public List<int> Flags { get; } = new();

    bool stopped;
    public Loopback()
    {
        thread = new Thread(Capture)
        {
            IsBackground = true,
            Name = "WASAPI verification capture"
        };
        thread.Start();
        ready.Wait();
        if (error != null)
        {
            thread.Join();
            throw new InvalidOperationException("WASAPI setup failed", error);
        }
    }

    void Capture()
    {
        try
        {
            using var enumerator = new MMDeviceEnumerator();
            using var device = enumerator.GetDefaultAudioEndpoint(DataFlow.Render, Role.Console);
            using var client = device.AudioClient;
            Device = device.FriendlyName;
            Rate = client.MixFormat.SampleRate;
            Channels = client.MixFormat.Channels;
            var format = WaveFormat.CreateIeeeFloatWaveFormat(Rate, Channels);
            client.Initialize(AudioClientShareMode.Shared, AudioClientStreamFlags.Loopback | AudioClientStreamFlags.AutoConvertPcm | AudioClientStreamFlags.SrcDefaultQuality, 1_000_000, 0, format, Guid.Empty);
            var capture = client.AudioCaptureClient;
            long countTotal = 0;
            client.Start();
            ready.Set();
            try
            {
                while (!stop.IsCancellationRequested)
                {
                    while (!stop.IsCancellationRequested && capture.GetNextPacketSize() > 0)
                    {
                        var pointer = capture.GetBuffer(out int count, out var flags, out long position, out long qpc);
                        try
                        {
                            double arrival = DesktopClock();
                            int bytes = checked(count * Channels * 4);
                            var buffer = new byte[bytes];
                            if ((flags & AudioClientBufferFlags.Silent) == 0)
                                Marshal.Copy(pointer, buffer, 0, bytes);
                            if ((flags & AudioClientBufferFlags.TimestampError) != 0 || ((flags & AudioClientBufferFlags.DataDiscontinuity) != 0 && countTotal > 0))
                                Flags.Add((int)flags);
                            Packets.Add(Obj("sample_start", countTotal, "count", count, "capture_start_perf_counter", qpc / 10_000_000.0, "callback_perf_counter", arrival, "device_position", position, "wasapi_flags", (int)flags));
                            countTotal += count;
                            data.Write(buffer);
                        }
                        finally
                        {
                            capture.ReleaseBuffer(count);
                        }
                    }

                    Thread.Sleep(5);
                }
            }
            finally
            {
                client.Stop();
            }
        }
        catch (Exception e)
        {
            error = e;
            ready.Set();
        }
    }

    static double DesktopClock() => Stopwatch.GetTimestamp() / (double)Stopwatch.Frequency;
    public void Stop()
    {
        if (stopped)
            return;
        stop.Cancel();
        thread.Join();
        stopped = true;
        if (error != null)
            throw new InvalidOperationException("WASAPI capture failed", error);
    }

    public byte[] Bytes
    {
        get
        {
            Stop();
            return data.ToArray();
        }
    }

    public double[] Samples
    {
        get
        {
            var bytes = Bytes;
            var floats = new float[bytes.Length / 4];
            Buffer.BlockCopy(bytes, 0, floats, 0, bytes.Length);
            return floats.Select(v => (double)v).ToArray();
        }
    }

    public double[] Mono()
    {
        var samples = Samples;
        return Enumerable.Range(0, samples.Length / Channels).Select(i => Enumerable.Range(0, Channels).Average(c => double.IsFinite(samples[i * Channels + c]) ? samples[i * Channels + c] : 0)).ToArray();
    }

    public void Save(string output)
    {
        var bytes = Bytes;
        File.WriteAllBytes(Path.Combine(output, "loopback.f32"), bytes);
        Write(Path.Combine(output, "packets.json"), Packets);
        using var wav = new WaveFileWriter(Path.Combine(output, "loopback.wav"), new WaveFormat(Rate, 16, Channels));
        foreach (var sample in Samples)
        {
            short value = (short)(Math.Clamp(double.IsFinite(sample) ? sample : 0, -1, 1) * 32767);
            wav.WriteByte((byte)value);
            wav.WriteByte((byte)(value >> 8));
        }
    }

    public void Dispose()
    {
        try
        {
            Stop();
        }
        finally
        {
            data.Dispose();
            stop.Dispose();
            ready.Dispose();
        }
    }
}

static class Audio
{
    public static JsonObject Tone(double[] mono, int rate, int hz, double required)
    {
        int size = rate / 10, windows = mono.Length / size;
        if (windows == 0)
            return Obj("passed", false, "reason", "no complete audio windows");
        var matches = new List<int>();
        double peakRms = 0, peakShare = 0;
        var spectrum = new Complex[size];
        for (int w = 0; w < windows; w++)
        {
            double mean = 0;
            for (int i = 0; i < size; i++)
                mean += mono[w * size + i];
            mean /= size;
            double square = 0;
            for (int i = 0; i < size; i++)
            {
                double v = mono[w * size + i] - mean;
                square += v * v;
                spectrum[i] = new Complex(v * (0.5 - 0.5 * Math.Cos(2 * Math.PI * i / (size - 1))), 0);
            }

            double rms = Math.Sqrt(square / size);
            Fourier.Forward(spectrum, FourierOptions.Matlab);
            double total = 0, band = 0;
            for (int i = 0; i <= size / 2; i++)
            {
                double p = spectrum[i].Magnitude * spectrum[i].Magnitude;
                total += p;
                if (Math.Abs(i * rate / (double)size - hz) <= 10)
                    band += p;
            }

            double share = band / Math.Max(total, 1e-30);
            peakRms = Math.Max(peakRms, rms);
            peakShare = Math.Max(peakShare, share);
            if (rms > 1e-5 && share >= 0.65)
                matches.Add(w);
        }

        double seconds = matches.Count * size / (double)rate;
        return Obj("passed", seconds >= required, "hz", hz, "dominant_seconds", seconds, "required_seconds", required, "first_seconds", matches.Count > 0 ? matches[0] * size / (double)rate : null, "last_seconds", matches.Count > 0 ? (matches[^1] + 1) * size / (double)rate : null, "peak_window_rms", peakRms, "peak_target_energy_fraction", peakShare);
    }

    public static byte[] Decode(string ffmpeg, params string[] args)
    {
        var r = V.Run(ffmpeg, new[] { "-v", "error", "-nostdin" }.Concat(args).Concat(new[] { "-ac", "1", "-ar", "8000", "-c:a", "pcm_f32le", "-f", "f32le", "pipe:1" }), timeout: 180);
        Require(r.Code == 0, "FFmpeg decode failed: " + System.Text.Encoding.UTF8.GetString(r.Err));
        return r.Out;
    }

    public static double[] Floats(byte[] bytes)
    {
        Require(bytes.Length % 4 == 0, "Partial float sample");
        var floats = new float[bytes.Length / 4];
        Buffer.BlockCopy(bytes, 0, floats, 0, bytes.Length);
        return floats.Select(x => (double)x).ToArray();
    }

    static double? CaptureTime(int index, JsonArray packets, int rate)
    {
        int input = (int)(index * rate / 8000.0);
        foreach (var p in packets)
        {
            int first = I(p, "sample_start");
            if (first <= input && input < first + I(p, "count"))
                return N(p, "capture_start_perf_counter") + (input - first) / (double)rate;
        }

        return null;
    }

    static double[] Convolution(double[] signal, double[] template)
    {
        int n = 1;
        while (n < signal.Length + template.Length - 1)
            n *= 2;
        var a = new Complex[n];
        var b = new Complex[n];
        for (int i = 0; i < signal.Length; i++)
            a[i] = signal[i];
        for (int i = 0; i < template.Length; i++)
            b[i] = template[template.Length - 1 - i];
        Fourier.Forward(a, FourierOptions.Matlab);
        Fourier.Forward(b, FourierOptions.Matlab);
        for (int i = 0; i < n; i++)
            a[i] *= b[i];
        Fourier.Inverse(a, FourierOptions.Matlab);
        return Enumerable.Range(template.Length - 1, signal.Length - template.Length + 1).Select(i => a[i].Real).ToArray();
    }

    public static JsonObject Match(double[] recorded, double[] reference, JsonArray packets, int rate, double offset, double length, bool spectral = false)
    {
        var template = reference.Skip((int)(offset * 8000)).Take((int)((offset + length) * 8000) - (int)(offset * 8000)).ToArray();
        Require(recorded.Length >= template.Length && template.Length > 0, "Reference or loopback too short");
        double[] num, localSum, localSq;
        double templateSum, templateNorm;
        int width, bins;
        int hop = spectral ? 128 : 1;
        if (!spectral)
        {
            double mean = template.Average();
            for (int i = 0; i < template.Length; i++)
                template[i] -= mean;
            width = template.Length;
            bins = 1;
            templateSum = template.Sum();
            templateNorm = Math.Sqrt(template.Sum(v => v * v));
            Require(templateNorm >= 1e-8, "Silent reference");
            num = Convolution(recorded, template);
            localSum = recorded;
            localSq = recorded.Select(v => v * v).ToArray();
        }
        else
        {
            double[][] Spectrum(double[] signal)
            {
                Require(signal.Length >= 512, "Not enough audio for spectral fingerprint");
                return Enumerable.Range(0, (signal.Length - 512) / 128 + 1).Select(w =>
                {
                    var f = Enumerable.Range(0, 512).Select(i => new Complex(signal[w * 128 + i] * (0.5 - 0.5 * Math.Cos(2 * Math.PI * i / 511)), 0)).ToArray();
                    Fourier.Forward(f, FourierOptions.Matlab);
                    return f.Skip(3).Take(217).Select(v => v.Magnitude).ToArray();
                }).ToArray();
            }

            var t = Spectrum(template);
            var s = Spectrum(recorded);
            width = t.Length;
            bins = 217;
            num = new double[s.Length - width + 1];
            for (int bin = 0; bin < bins; bin++)
            {
                var c = Convolution(s.Select(row => row[bin]).ToArray(), t.Select(row => row[bin]).ToArray());
                for (int i = 0; i < num.Length; i++)
                    num[i] += c[i];
            }

            localSum = s.Select(row => row.Sum()).ToArray();
            localSq = s.Select(row => row.Sum(v => v * v)).ToArray();
            templateSum = t.Sum(row => row.Sum());
            double avg = templateSum / (width * bins);
            double templateEnergy = 0;
            foreach (double[] row in t)
                foreach (double value in row)
                    templateEnergy += (value - avg) * (value - avg);
            templateNorm = Math.Sqrt(templateEnergy);
        }

        var sums = new double[localSum.Length + 1];
        var squares = new double[localSq.Length + 1];
        for (int i = 0; i < localSum.Length; i++)
        {
            sums[i + 1] = sums[i] + localSum[i];
            squares[i + 1] = squares[i] + localSq[i];
        }

        int best = 0;
        double bestScore = double.NegativeInfinity, bestCorrelation = 0;
        for (int i = 0; i < num.Length; i++)
        {
            double sum = sums[i + width] - sums[i], variance = squares[i + width] - squares[i] - sum * sum / (width * bins);
            double energy = Math.Sqrt(Math.Max(variance, 0)) * templateNorm;
            double numerator = num[i] - (spectral ? sum * templateSum / (width * bins) : 0);
            double correlation = energy > 1e-8 ? numerator / energy : 0;
            double score = spectral ? correlation : Math.Abs(correlation);
            if (score > bestScore)
            {
                bestScore = score;
                best = i;
                bestCorrelation = correlation;
            }
        }

        var result = Obj("correlation", bestCorrelation, "recorded_sample_seconds", best * hop / 8000.0, "match_start_perf_counter", CaptureTime(best * hop, packets, rate), "reference_offset_seconds", offset, "reference_length_seconds", length);
        if (!spectral)
        {
            result["absolute_correlation"] = Math.Abs(bestCorrelation);
            result["reference_rms"] = Math.Sqrt(template.Sum(v => v * v) / template.Length);
        }

        return result;
    }
}
