using System.Diagnostics;
using System.Net;
using System.Net.Sockets;
using System.Text.Json.Nodes;
using static V;

static class LanChecks
{
    const string Map = "sdk-network.yrm";
    public static int Run(string[] args, string self)
    {
        var a = new Cli(args, "Run two isolated ordinary LAN clients and verify recordings.", "game fixture client replay-audit output", "host-port guest-port timeout");
        if (a.Help)
            return 0;
        var game = a.Path("game");
        var fixture = a.Path("fixture");
        var client = a.Path("client");
        var auditor = a.Path("replay-audit");
        var output = a.Path("output");
        foreach (var p in new[]
        {
            client,
            auditor,
            Path.Combine(fixture, "multiplayer.map")
        }

        )
            Require(File.Exists(p), "Missing input: " + p);
        int hp = a.Integer("host-port", 33120), gp = a.Integer("guest-port", 33130), timeout = a.Integer("timeout", 180);
        var ports = new[]
        {
            hp,
            hp + 2,
            gp,
            gp + 2
        };
        Require(ports.Distinct().Count() == 4 && ports.All(p => p >= 1024 && p <= 65535), "Four distinct primary/alternate ports above 1023 required");
        Require(timeout >= 30 && timeout <= 300, "timeout must be between 30 and 300 seconds");
        var probes = new List<Socket>();
        try
        {
            foreach (var p in ports)
            {
                var socket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
                probes.Add(socket);
                socket.Bind(new IPEndPoint(IPAddress.Loopback, p));
            }
        }
        finally
        {
            foreach (var p in probes)
                p.Dispose();
        }

        NewDirectory(output);
        var commands = new JsonArray();
        var inputs = Obj(new[] { "multiplayer.map", "mission.ts", "sdk.ts" }.SelectMany(n => new object? [] { n, HashFile(Path.Combine(fixture, n)) }).ToArray());
        var report = Obj("client_sha256", HashFile(client), "replay_audit_sha256", HashFile(auditor), "verifier_sha256", HashFile(self), "inputs", inputs);
        var processes = new List<Process>();
        var pipes = new List<(ProcessOutput Output, string Path)>();
        int[] exitCodes = Array.Empty<int>();
        var forced = new JsonArray();
        double start = Stopwatch.GetTimestamp() / (double)Stopwatch.Frequency;
        try
        {
            foreach (var(role, local, peer)in new[]
            {
                ("host", hp, gp),
                ("guest", gp, hp)
            }

            )
            {
                var root = Path.Combine(output, role);
                Directory.CreateDirectory(root);
                Prepare(game, root, true);
                var install = Path.Combine(root, "install");
                foreach (var dir in new[]
                {
                    install,
                    Path.Combine(root, "settings")
                }

                )
                    File.WriteAllText(Path.Combine(dir, ".vera20k-lan-capture-root"), "VERA20k isolated shell capture fixture\n");
                File.Copy(Path.Combine(fixture, "multiplayer.map"), Path.Combine(install, Map), true);
                var command = new List<string>
                {
                    "--shell-capture",
                    "lan-live-" + role,
                    "--width",
                    "800",
                    "--height",
                    "600",
                    "--cursor-x",
                    "400",
                    "--cursor-y",
                    "300",
                    "--output",
                    Path.Combine(root, "capture"),
                    "--lan-bind",
                    $"127.0.0.1:{local}",
                    "--lan-peer",
                    $"127.0.0.1:{peer}",
                    "--shell-capture-timeout-seconds",
                    timeout.ToString()
                };
                if (role == "host")
                    command.AddRange(new[] { "--lan-map", Map });
                commands.Add(Node(new[] { client }.Concat(command).ToArray()));
                var p = Start(client, command, root, new Dictionary<string, string> { { "RA2_DIR", install }, { "RUST_LOG", "info" } });
                processes.Add(p);
                pipes.Add((new ProcessOutput(p), Path.Combine(root, "client.log")));
            }

            while (Stopwatch.GetTimestamp() / (double)Stopwatch.Frequency - start < timeout + 10)
            {
                if (processes.All(p => p.HasExited) || processes.Any(p => p.HasExited && p.ExitCode != 0))
                    break;
                Thread.Sleep(250);
            }
        }
        finally
        {
            var cleanupErrors = new List<Exception>();
            foreach (var p in processes)
            {
                try
                {
                    if (!p.HasExited)
                    {
                        forced.Add(p.Id);
                        p.Kill(true);
                        Require(p.WaitForExit(10000), "Could not stop owned LAN client");
                    }
                }
                catch (Exception e)
                {
                    cleanupErrors.Add(e);
                }
            }

            foreach (var pipe in pipes)
            {
                try
                {
                    pipe.Output.Complete(pipe.Path);
                }
                catch (Exception e)
                {
                    cleanupErrors.Add(e);
                }
                finally
                {
                    pipe.Output.Dispose();
                }
            }

            exitCodes = processes.Select(p => p.HasExited ? p.ExitCode : -1).ToArray();
            foreach (var p in processes)
                p.Dispose();
            if (cleanupErrors.Count > 0)
                throw new AggregateException("LAN client cleanup failed", cleanupErrors);
        }

        var receipts = new JsonObject();
        foreach (var role in new[]
        {
            "host",
            "guest"
        }

        )
        {
            var path = Path.Combine(output, role, "capture", "capture.json");
            if (File.Exists(path))
                receipts[role] = Read(path);
        }

        report["terminated_owned_processes"] = forced;
        report["exit_codes"] = Node(exitCodes);
        report["elapsed_seconds"] = Stopwatch.GetTimestamp() / (double)Stopwatch.Frequency - start;
        report["receipts"] = receipts;
        var checks = new JsonObject();
        try
        {
            Pair(report, checks);
            if (receipts.Count == 2)
                Replays(report, checks, output, auditor, commands);
        }
        catch (Exception e)
        {
            checks["valid_receipt_schema"] = false;
            report["verification_error"] = e.Message;
        }

        report["commands"] = commands;
        report["verifier_sources"] = ToolSources(self);
        report["scope"] = "two owned App processes on loopback UDP; two rounds, 300 native checksums, strong hashes and terminal owners; readonly SDK timing/team observations from four strictly verified actual recordings linked to live terminal hashes. No separate-machine, WOL transport, network save/load or original SAV compatibility claim.";
        return Finish(output, report, checks);
    }

    static void Pair(JsonNode r, JsonObject checks)
    {
        checks["two_normal_process_exits"] = Eq(Get(r, "exit_codes"), Node(new[] { 0, 0 }));
        checks["no_forced_termination"] = !A(r, "terminated_owned_processes").Any();
        checks["two_receipts"] = (Get(r, "receipts") as JsonObject)?.Count == 2 && Get(r, "receipts.host") != null && Get(r, "receipts.guest") != null;
        if (!B(checks, "two_receipts"))
            return;
        foreach (var role in new[]
        {
            "host",
            "guest"
        }

        )
        {
            var lan = Get(r, $"receipts.{role}.lan")!;
            checks[role + "_two_rounds"] = A(lan, "rounds").Count() == 2;
            checks[role + "_menu_cleanup"] = B(lan, "returned_to_menu") && new[]
            {
                "settled",
                "scenario_retired",
                "session_retired",
                "setup_retired",
                "transport_retired",
                "visits_retired"
            }.All(k => B(lan, "menu_return." + k));
        }

        if (!B(checks, "host_two_rounds") || !B(checks, "guest_two_rounds"))
            return;
        for (int i = 0; i < 2; i++)
        {
            var host = Get(r, $"receipts.host.lan.rounds.{i}")!;
            var guest = Get(r, $"receipts.guest.lan.rounds.{i}")!;
            var hr = Get(host, "runtime")!;
            var gr = Get(guest, "runtime")!;
            foreach (var round in new[]
            {
                host,
                guest
            }

            )
            {
                Required(round, "result");
                var runtime = Required(round, "runtime");
                foreach (string key in new[]
                {
                    "startup.seed",
                    "process_id",
                    "map_admission.effective_digest",
                    "map_admission.generated"
                }

                )
                    Required(runtime, key);
                Field(runtime, "failure"); // Explicit JSON null means no failure; an absent field is not evidence.
            }

            var prefix = $"round{i}_";
            checks[prefix + "same_seed"] = Eq(Get(hr, "startup.seed"), Get(gr, "startup.seed"));
            checks[prefix + "different_processes"] = !Eq(Get(hr, "process_id"), Get(gr, "process_id"));
            checks[prefix + "native_300_equal"] = A(hr, "native_checksums").Count() == 300 && Eq(Get(hr, "native_checksums"), Get(gr, "native_checksums"));
            checks[prefix + "strong_20_equal"] = Eq(Get(hr, "simulation_hashes"), Get(gr, "simulation_hashes")) && A(hr, "simulation_hashes").Select(row => I(row, "0")).SequenceEqual(Enumerable.Range(1, 20).Select(v => v * 15));
            checks[prefix + "mobile_objects_equal"] = A(hr, "mobile_objects").Any() && Eq(Get(hr, "mobile_objects"), Get(gr, "mobile_objects"));
            checks[prefix + "terminal_equal"] = Eq(Get(host, "terminal_simulation"), Get(guest, "terminal_simulation"));
            var terminal = Get(host, "terminal_simulation")!;
            checks[prefix + "terminal_recorded"] = N(terminal, "tick") >= 300 && Eq(Get(terminal, "recorded_hashes.-1"), Arr(new[] { Get(terminal, "tick"), Get(terminal, "hash") })) && new[]
            {
                "trigger_runtime",
                "team_script_vm"
            }.All(owner => A(terminal, "state_hash_owners").Any(row => S(row, "0") == owner));
            checks[prefix + "same_results_and_return_to_room"] = Eq(Get(host, "result"), Get(guest, "result")) && B(host, "returned_to_room") && B(guest, "returned_to_room");
            checks[prefix + "same_effective_map"] = Eq(Get(hr, "map_admission.effective_digest"), Get(gr, "map_admission.effective_digest"));
            foreach (var(role, runtime)in new[]
            {
                ("host", hr),
                ("guest", gr)
            }

            )
            {
                var key = prefix + role + "_";
                var admission = Get(runtime, "map_admission")!;
                checks[key + "authored_map_bytes"] = S(admission, "file") == Map && !B(admission, "generated") && I(admission, "capacity") == 3 && S(admission, "source_sha256") == S(Get(r, "inputs")!["multiplayer.map"]);
                checks[key + "two_live_participants"] = I(runtime, "participant_count") == 2 && I(runtime, "active_participant_count") == 2 && I(runtime, "cpu_count") == 0;
                checks[key + "no_network_failure"] = Get(runtime, "failure") == null && S(runtime, "checksum_failure") == "None";
                var actions = A(runtime, "actions").ToArray();
                checks[key + "move_stop_through_maxahead"] = actions.Length == 2 && actions.Select(a => S(a, "input")).SequenceEqual(new[] { "tactical Move", "Stop" }) && actions.All(a => B(a, "applied") && I(a, "delay_frames") == 10 && N(a, "application_frame") == N(a, "native_frame") + 10) && B(runtime, "observed_movement") && Get(runtime, "stopped_position") != null;
            }
        }
    }

    static void Replays(JsonObject report, JsonObject checks, string output, string auditor, JsonArray commands)
    {
        var audits = new JsonObject();
        foreach (var role in new[]
        {
            "host",
            "guest"
        }

        )
        {
            var root = Path.Combine(output, role);
            var replayDir = Path.Combine(root, "replays");
            var recordings = Directory.Exists(replayDir) ? Directory.GetFiles(replayDir, "*.json").Order(StringComparer.Ordinal).ToArray() : Array.Empty<string>();
            checks[role + "_two_recordings"] = recordings.Length == 2;
            var rows = new JsonArray();
            audits[role] = rows;
            for (int i = 0; i < recordings.Length; i++)
            {
                var path = Path.Combine(root, $"replay-sdk-{i}.json");
                var cmd = new[]
                {
                    Path.Combine(root, "install"),
                    recordings[i],
                    path
                };
                commands.Add(Node(new[] { auditor }.Concat(cmd).ToArray()));
                JsonNode audit;
                bool ok;
                try
                {
                    var child = V.Run(auditor, cmd, timeout: 90, log: Path.Combine(root, $"replay-sdk-{i}.log"));
                    audit = Read(path);
                    ok = child.Code == 0 && B(audit, "passed");
                }
                catch (Exception e)
                {
                    audit = Obj("passed", false, "error", e.Message);
                    ok = false;
                }

                rows.Add(audit);
                var key = $"round{i}_{role}_";
                checks[key + "strict_replay_and_sdk"] = ok;
                if (!ok)
                    continue;
                var rounds = A(report, $"receipts.{role}.lan.rounds").ToArray();
                if (i >= rounds.Length)
                {
                    checks[key + "replay_matches_live_round"] = false;
                    continue;
                }

                var live = rounds[i];
                checks[key + "replay_matches_live_round"] = Eq(Get(audit, "seed"), Get(live, "runtime.startup.seed")) && S(audit, "map_sha256") == S(Get(report, "inputs")!["multiplayer.map"]) && Eq(Get(audit, "verification.final_tick"), Get(live, "terminal_simulation.tick")) && Eq(Get(audit, "verification.final_state_hash"), Get(live, "terminal_simulation.hash")) && I(audit, "verification.checked_hashes") == A(live, "terminal_simulation.recorded_hashes").Count();
            }
        }

        for (int i = 0; i < 2; i++)
        {
            if (A(audits, "host").Count() > i && A(audits, "guest").Count() > i && B(audits, $"host.{i}.passed") && B(audits, $"guest.{i}.passed"))
                foreach (var field in new[]
                {
                    "at_300",
                    "births",
                    "stages"
                }

                )
                    checks[$"round{i}_sdk_{field}_equal"] = Eq(Get(audits, $"host.{i}.{field}"), Get(audits, $"guest.{i}.{field}"));
            else
                checks[$"round{i}_sdk_pair_equal"] = false;
        }

        report["replay_audits"] = audits;
    }
}
