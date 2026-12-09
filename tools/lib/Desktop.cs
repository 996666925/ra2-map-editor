using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json.Nodes;
using static V;

sealed class OwnedWindow
{
    public IntPtr Handle { get; }

    delegate bool EnumProc(IntPtr hwnd, IntPtr param);
    [StructLayout(LayoutKind.Sequential)]
    struct Rect
    {
        public int Left, Top, Right, Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Point
    {
        public int X, Y;
        public Point(int x, int y)
        {
            X = x;
            Y = y;
        }
    }

    [DllImport("user32.dll")]
    static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")]
    static extern bool EnumWindows(EnumProc callback, IntPtr param);
    [DllImport("user32.dll")]
    static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int size);
    [DllImport("user32.dll")]
    static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")]
    static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")]
    static extern bool AttachThreadInput(uint a, uint b, bool attach);
    [DllImport("user32.dll")]
    static extern bool BringWindowToTop(IntPtr hwnd);
    [DllImport("user32.dll")]
    static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")]
    static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")]
    static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")]
    static extern bool ClientToScreen(IntPtr hwnd, ref Point point);
    [DllImport("user32.dll")]
    static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")]
    static extern bool MoveWindow(IntPtr hwnd, int x, int y, int width, int height, bool repaint);
    [DllImport("user32.dll")]
    static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")]
    static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
    [DllImport("user32.dll")]
    static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")]
    static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    public OwnedWindow(int pid, bool allowTitleClick = false)
    {
        SetProcessDpiAwarenessContext(new IntPtr(-4));
        var windows = new List<IntPtr>();
        EnumWindows((h, _) =>
        {
            GetWindowThreadProcessId(h, out uint owner);
            var title = new StringBuilder(256);
            GetWindowText(h, title, 256);
            if (owner == pid && IsWindowVisible(h) && title.ToString() == "VERA20K")
                windows.Add(h);
            return true;
        }, IntPtr.Zero);
        Require(windows.Count == 1, $"Expected one owned VERA20K window; found {windows.Count}");
        Handle = windows[0];
        uint source = GetWindowThreadProcessId(GetForegroundWindow(), out _), target = GetWindowThreadProcessId(Handle, out _);
        bool attached = source != target && AttachThreadInput(source, target, true);
        try
        {
            BringWindowToTop(Handle);
            SetForegroundWindow(Handle);
        }
        finally
        {
            if (attached)
                AttachThreadInput(source, target, false);
        }

        MoveWindow(Handle, 40, 40, 1024, 800, true);
        GetClientRect(Handle, out var rect);
        MoveWindow(Handle, 40, 40, 2024 - rect.Right, 1536 - rect.Bottom, true);
        Thread.Sleep(500);
        if (allowTitleClick && GetForegroundWindow() != Handle)
        {
            GetWindowRect(Handle, out rect);
            var point = new Point((rect.Left + rect.Right) / 2, rect.Top + 10);
            Require(WindowFromPoint(point) == Handle, "Owned title bar is obscured; cannot activate client");
            SetCursorPos(point.X, point.Y);
            mouse_event(2, 0, 0, 0, UIntPtr.Zero);
            Thread.Sleep(100);
            mouse_event(4, 0, 0, 0, UIntPtr.Zero);
            Thread.Sleep(300);
            Check();
        }
    }

    public void Check()
    {
        Require(GetForegroundWindow() == Handle, "Owned client lost foreground; capture stopped");
        Require(GetClientRect(Handle, out var r) && r.Right == 1000 && r.Bottom == 736, "Client viewport changed");
    }

    public void Click(int x, int y, bool moveFirst = false)
    {
        Check();
        if (moveFirst)
        {
            var p = new Point(x - 12, y);
            ClientToScreen(Handle, ref p);
            SetCursorPos(p.X, p.Y);
            Thread.Sleep(150);
        }

        var point = new Point(x, y);
        Require(ClientToScreen(Handle, ref point) && SetCursorPos(point.X, point.Y), "Could not move pointer");
        Thread.Sleep(300);
        Check();
        Require(WindowFromPoint(point) == Handle, "Click target is obscured by another window");
        mouse_event(2, 0, 0, 0, UIntPtr.Zero);
        try
        {
            Thread.Sleep(150);
        }
        finally
        {
            mouse_event(4, 0, 0, 0, UIntPtr.Zero);
        }

        Check();
    }

    public void Key(byte code)
    {
        Check();
        keybd_event(code, 0, 0, UIntPtr.Zero);
        try
        {
            Thread.Sleep(40);
        }
        finally
        {
            keybd_event(code, 0, 2, UIntPtr.Zero);
        }

        Check();
        Thread.Sleep(40);
    }

    public void Text(string text)
    {
        foreach (char c in text)
        {
            Require(c == ' ' || c is >= 'a' and <= 'z', "Description requires lower-case ASCII");
            Key((byte)(c == ' ' ? 32 : char.ToUpperInvariant(c)));
        }
    }

    public byte[] Capture(string path)
    {
        Check();
        var point = new Point();
        Require(ClientToScreen(Handle, ref point), "Could not locate client");
        using var bitmap = new Bitmap(1000, 736, PixelFormat.Format32bppArgb);
        using (var graphics = Graphics.FromImage(bitmap))
            graphics.CopyFromScreen(point.X, point.Y, 0, 0, new Size(1000, 736), CopyPixelOperation.SourceCopy);
        Check();
        var data = bitmap.LockBits(new Rectangle(0, 0, 1000, 736), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        var raw = new byte[1000 * 736 * 4];
        try
        {
            for (int y = 0; y < 736; y++)
                Marshal.Copy(data.Scan0 + y * data.Stride, raw, y * 4000, 4000);
        }
        finally
        {
            bitmap.UnlockBits(data);
        }

        for (int i = 3; i < raw.Length; i += 4)
            raw[i] = 255;
        Png(path, raw, 1000, 736, 4000);
        return raw;
    }

    public void Close() => PostMessage(Handle, 0x10, IntPtr.Zero, IntPtr.Zero);
}

sealed class LoggedClient : IDisposable
{
    public Process Process { get; }

    readonly ProcessOutput output;
    bool stopped;
    readonly string log;
    public bool Forced { get; private set; }

    public LoggedClient(string client, string fixture, string log, IEnumerable<string>? args = null)
    {
        this.log = log;
        Process = Start(client, args ?? new[] { "-WIN" }, fixture, new Dictionary<string, string> { { "RUST_LOG", "info" } });
        output = new ProcessOutput(Process);
    }

    public void Stop(OwnedWindow? window)
    {
        if (stopped)
            return;
        try
        {
            if (!Process.HasExited)
            {
                window?.Close();
                if (!Process.WaitForExit(10000))
                {
                    Forced = true;
                    Process.Kill(true);
                    Require(Process.WaitForExit(10000), "Could not stop owned client");
                }
            }
        }
        finally
        {
            stopped = true;
            output.Complete(log);
        }
    }

    public void Dispose()
    {
        try
        {
            Stop(null);
        }
        finally
        {
            output.Dispose();
            Process.Dispose();
        }
    }
}

static class Desktop
{
    public static double Now => Stopwatch.GetTimestamp() / (double)Stopwatch.Frequency;

    public static T Wait<T>(Func<T> test, Func<T, bool> accept, double seconds, string message)
    {
        double end = Now + seconds;
        while (Now < end)
        {
            var value = test();
            if (accept(value))
                return value;
            Thread.Sleep(200);
        }

        throw new TimeoutException(message);
    }

    public static bool[, ] Mask(byte[] raw, string kind, int x, int y, int width, int height)
    {
        var mask = new bool[height, width];
        for (int j = 0; j < height; j++)
            for (int i = 0; i < width; i++)
            {
                int p = ((y + j) * 1000 + x + i) * 4;
                byte b = raw[p], g = raw[p + 1], r = raw[p + 2];
                mask[j, i] = kind switch
                {
                    "cyan" => b > 150 && g > 80 && r < 80,
                    "subtitle" => r > 200 && g > 95 && b < 220,
                    _ => b < 65 && g > 175 && r > 175
                };
            }

        return mask;
    }
}

sealed class GameFont
{
    public byte[] Raw { get; }

    readonly int bpr, rows, stride;
    readonly Dictionary<(string, double), List<bool[, ]>> cache = new();
    public GameFont(string path)
    {
        Raw = File.ReadAllBytes(path);
        uint U(int offset) => System.Buffers.Binary.BinaryPrimitives.ReadUInt32LittleEndian(Raw.AsSpan(offset));
        Require(U(0) == 0x546E6F66, "Expected production GAME.FNT");
        bpr = (int)U(8);
        rows = (int)U(12);
        stride = (int)U(24);
    }

    bool[, ] Text(string text)
    {
        var glyphs = new List<(int Offset, int Width)>();
        foreach (char c in text)
        {
            int index = System.Buffers.Binary.BinaryPrimitives.ReadUInt16LittleEndian(Raw.AsSpan(28 + c * 2));
            Require(index != 0, "Font lacks " + c);
            int offset = 28 + 131072 + (index - 1) * stride;
            glyphs.Add((offset, Raw[offset]));
        }

        int width = glyphs.Sum(g => g.Width + 1) - 1;
        var bitmap = new bool[rows, width];
        int x = 0;
        foreach (var g in glyphs)
        {
            for (int y = 0; y < rows; y++)
                for (int i = 0; i < g.Width; i++)
                    bitmap[y, x + i] = (Raw[g.Offset + 1 + y * bpr + i / 8] & (128 >> (i % 8))) != 0;
            x += g.Width + 1;
        }

        return bitmap;
    }

    static IEnumerable<(int Y, int X)> Points(bool[, ] mask)
    {
        for (int y = 0; y < mask.GetLength(0); y++)
            for (int x = 0; x < mask.GetLength(1); x++)
                if (mask[y, x])
                    yield return (y, x);
    }

    static bool[, ] Trim(bool[, ] mask)
    {
        var points = Points(mask).ToArray();
        if (points.Length == 0)
            return new bool[0, 0];
        int y0 = points.Min(p => p.Y), x0 = points.Min(p => p.X);
        var result = new bool[points.Max(p => p.Y) - y0 + 1, points.Max(p => p.X) - x0 + 1];
        foreach (var p in points)
            result[p.Y - y0, p.X - x0] = true;
        return result;
    }

    List<bool[, ]> Templates(string text, double scale)
    {
        if (cache.TryGetValue((text, scale), out var list))
            return list;
        list = new();
        var source = Text(text);
        for (int py = 0; py < (scale == 1 ? 1 : 8); py++)
            for (int px = 0; px < (scale == 1 ? 1 : 8); px++)
            {
                var bitmap = new bool[(int)(source.GetLength(0) * scale), (int)(source.GetLength(1) * scale)];
                for (int y = 0; y < bitmap.GetLength(0); y++)
                    for (int x = 0; x < bitmap.GetLength(1); x++)
                        bitmap[y, x] = source[Math.Clamp((int)Math.Floor((y + 0.5 - py / 8.0) / scale), 0, source.GetLength(0) - 1), Math.Clamp((int)Math.Floor((x + 0.5 - px / 8.0) / scale), 0, source.GetLength(1) - 1)];
                bitmap = Trim(bitmap);
                if (!list.Any(old => Same(old, bitmap)))
                    list.Add(bitmap);
            }

        cache[(text, scale)] = list;
        return list;
    }

    static bool Same(bool[, ] a, bool[, ] b)
    {
        if (a.GetLength(0) != b.GetLength(0) || a.GetLength(1) != b.GetLength(1))
            return false;
        return a.Cast<bool>().SequenceEqual(b.Cast<bool>());
    }

    public bool Find(bool[, ] mask, string text, double scale = 1)
    {
        foreach (var template in Templates(text, scale))
        {
            var points = Points(template).ToArray();
            if (points.Length == 0)
                continue;
            foreach (var p in Points(mask))
            {
                int y = p.Y - points[0].Y, x = p.X - points[0].X;
                if (y < 0 || x < 0 || y + template.GetLength(0) > mask.GetLength(0) || x + template.GetLength(1) > mask.GetLength(1))
                    continue;
                bool match = true;
                for (int j = 0; j < template.GetLength(0) && match; j++)
                    for (int i = 0; i < template.GetLength(1); i++)
                        if (mask[y + j, x + i] != template[j, i])
                        {
                            match = false;
                            break;
                        }

                if (match)
                    return true;
            }
        }

        return false;
    }

    public bool Isolated(bool[, ] mask, string text, int clipBottom = 0)
    {
        var actual = Trim(mask);
        if (actual.Length == 0)
            return false;
        foreach (var template in Templates(text, 736.0 / 600))
        {
            int th = template.GetLength(0) - clipBottom, tw = template.GetLength(1), ah = actual.GetLength(0), aw = actual.GetLength(1);
            if (th <= 0 || Math.Abs(th - ah) > 2 || Math.Abs(tw - aw) > 2)
                continue;
            int total = actual.Cast<bool>().Count(v => v);
            for (int y = 0; y < th; y++)
                for (int x = 0; x < tw; x++)
                    if (template[y, x])
                        total++;
            for (int dy = -2; dy <= 2; dy++)
                for (int dx = -2; dx <= 2; dx++)
                {
                    int intersection = 0;
                    for (int y = 0; y < th; y++)
                        for (int x = 0; x < tw; x++)
                        {
                            int ay = y + dy, ax = x + dx;
                            if (ay >= 0 && ax >= 0 && ay < ah && ax < aw && template[y, x] && actual[ay, ax])
                                intersection++;
                        }

                    if (intersection / (double)Math.Max(1, total - intersection) >= 0.8)
                        return true;
                }
        }

        return false;
    }
}
