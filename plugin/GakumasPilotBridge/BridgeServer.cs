using System;
using System.Collections.Concurrent;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace GakumasPilotBridge
{
    internal sealed class PendingWork
    {
        public long RequestId;
        public string Method;
        public JsonElement Params;
        public long DeadlineTicks;
        public volatile int State; // 0 = queued (not_started), 1 = running (dispatched), 2 = done
        public TaskCompletionSource<string> Completion;
    }

    internal sealed class BridgeServer
    {
        private readonly string _host;
        private readonly int _port;
        private readonly ConcurrentQueue<PendingWork> _queue = new ConcurrentQueue<PendingWork>();
        private readonly ConcurrentDictionary<int, StreamWriter> _clients = new ConcurrentDictionary<int, StreamWriter>();
        private readonly object _writeLock = new object();
        private TcpListener _listener;
        private int _nextClientId;
        private long _eventSeq;
        private volatile bool _running;

        internal static readonly JsonSerializerOptions JsonOpts = new JsonSerializerOptions
        {
            PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
            Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping
        };

        public BridgeServer(string host, int port)
        {
            _host = host;
            _port = port;
        }

        public void Start()
        {
            _running = true;
            var ip = IPAddress.TryParse(_host, out var parsed) ? parsed : IPAddress.Loopback;
            _listener = new TcpListener(ip, _port);
            _listener.Start();
            Task.Run(AcceptLoopAsync);
        }

        public bool TryDequeue(out PendingWork work) => _queue.TryDequeue(out work);

        public void BroadcastEvent(string kind, object payload)
        {
            if (_clients.IsEmpty) return;
            long seq = Interlocked.Increment(ref _eventSeq);
            var msg = new
            {
                type = "event",
                seq = seq,
                tsMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds(),
                kind = kind,
                payload = payload
            };
            string line = JsonSerializer.Serialize(msg, JsonOpts) + "\n";
            foreach (var kv in _clients)
            {
                try
                {
                    lock (_writeLock)
                    {
                        kv.Value.Write(line);
                        kv.Value.Flush();
                    }
                }
                catch
                {
                    _clients.TryRemove(kv.Key, out _);
                }
            }
        }

        private async Task AcceptLoopAsync()
        {
            while (_running)
            {
                try
                {
                    var tcp = await _listener.AcceptTcpClientAsync();
                    tcp.NoDelay = true;
                    int cid = Interlocked.Increment(ref _nextClientId);
                    Func<Task> work = () => HandleClientAsync(cid, tcp);
                    _ = Task.Run(work);
                }
                catch (Exception e)
                {
                    if (_running) BridgePlugin.SharedLog?.LogWarning("Bridge accept error: " + e.Message);
                    await Task.Delay(200);
                }
            }
        }

        private async Task HandleClientAsync(int cid, TcpClient tcp)
        {
            using (tcp)
            using (var stream = tcp.GetStream())
            using (var reader = new StreamReader(stream, new UTF8Encoding(false)))
            using (var writer = new StreamWriter(stream, new UTF8Encoding(false)) { AutoFlush = true })
            {
                try
                {
                    SendHello(writer);
                    _clients[cid] = writer;
                    while (_running && tcp.Connected)
                    {
                        string line = await reader.ReadLineAsync();
                        if (line == null) break;
                        if (string.IsNullOrWhiteSpace(line)) continue;
                        string respLine = await HandleLineAsync(line);
                        if (!string.IsNullOrEmpty(respLine))
                        {
                            lock (_writeLock)
                            {
                                writer.Write(respLine);
                                writer.Flush();
                            }
                        }
                    }
                }
                catch (Exception e)
                {
                    BridgePlugin.SharedLog?.LogDebug($"Bridge client #{cid} closed: {e.Message}");
                }
                finally
                {
                    _clients.TryRemove(cid, out _);
                }
            }
        }

        private void SendHello(StreamWriter writer)
        {
            var hello = new
            {
                type = "hello",
                protocolVersion = 2,
                pluginVersion = BridgePlugin.PluginVersion,
                appVersion = MainThreadPump.CachedAppVersion ?? "",
                masterHash = MainThreadPump.CachedMasterHash ?? "",
                pid = Process.GetCurrentProcess().Id
            };
            string line = JsonSerializer.Serialize(hello, JsonOpts) + "\n";
            lock (_writeLock)
            {
                writer.Write(line);
                writer.Flush();
            }
        }

        private async Task<string> HandleLineAsync(string line)
        {
            try
            {
                using var doc = JsonDocument.Parse(line);
                var root = doc.RootElement;
                string type = root.TryGetProperty("type", out var tEl) ? tEl.GetString() : "";

                if (type == "ping")
                {
                    long id = root.TryGetProperty("id", out var idEl) ? idEl.GetInt64() : 0;
                    var pong = new
                    {
                        type = "pong",
                        id = id,
                        tsMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds(),
                        mainThreadAlive = MainThreadPump.IsAlive,
                        frameCount = MainThreadPump.FrameCounter
                    };
                    return JsonSerializer.Serialize(pong, JsonOpts) + "\n";
                }

                if (type != "request") return null;

                long reqId = root.TryGetProperty("id", out var rId) ? rId.GetInt64() : 0;
                string method = root.TryGetProperty("method", out var mEl) ? mEl.GetString() ?? "" : "";
                int timeoutMs = root.TryGetProperty("timeoutMs", out var toEl) ? toEl.GetInt32() : 10000;
                if (timeoutMs < 200) timeoutMs = 200;
                JsonElement clonedParams = root.TryGetProperty("params", out var pEl)
                    ? pEl.Clone()
                    : JsonDocument.Parse("{}").RootElement.Clone();

                var work = new PendingWork
                {
                    RequestId = reqId,
                    Method = method,
                    Params = clonedParams,
                    DeadlineTicks = DateTime.UtcNow.AddMilliseconds(timeoutMs).Ticks,
                    State = 0,
                    Completion = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously)
                };
                _queue.Enqueue(work);

                var completed = await Task.WhenAny(work.Completion.Task, Task.Delay(timeoutMs));
                if (completed == work.Completion.Task)
                    return await work.Completion.Task;

                // Timeout: strictly report execution boundary!
                bool claimed = Interlocked.CompareExchange(ref work.State, 2, 0) == 0;
                string boundary = claimed ? "not_started" : "dispatched";
                return SerializeError(reqId, boundary, "GAME_TIMEOUT",
                    $"method '{method}' timed out after {timeoutMs}ms (execution={boundary})");
            }
            catch (Exception e)
            {
                return SerializeError(0, "not_started", "PROTOCOL_ERROR", e.Message);
            }
        }

        internal static string SerializeOk(long reqId, object result)
        {
            var resp = new
            {
                type = "response",
                id = reqId,
                ok = true,
                execution = "completed",
                result = result
            };
            return JsonSerializer.Serialize(resp, JsonOpts) + "\n";
        }

        internal static string SerializeError(long reqId, string execution, string code, string message)
        {
            var resp = new
            {
                type = "response",
                id = reqId,
                ok = false,
                execution = execution,
                result = (object)null,
                error = new { code = code, message = message }
            };
            return JsonSerializer.Serialize(resp, JsonOpts) + "\n";
        }
    }
}
