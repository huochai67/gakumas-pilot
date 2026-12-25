using System;
using System.Threading;
using UnityEngine;

namespace GakumasPilotBridge
{
    /// <summary>
    /// Minimal Il2Cpp MonoBehaviour: drains up to 4 commands per frame and pushes
    /// state-change NDJSON events to pilot-core with zero managed-type signatures.
    /// </summary>
    public sealed class MainThreadPump : MonoBehaviour
    {
        public MainThreadPump(IntPtr ptr) : base(ptr) { }

        internal static long FrameCounter;
        internal static long LastFrameUtcTicks;
        internal static string CachedAppVersion = "";
        internal static string CachedMasterHash = "";

        private static string _lastScreen = "";
        private static string _lastScreenState = "";
        private static string _lastTopLayer = "";
        private static bool _lastSheetReady;
        private static bool _lastLayersActive;
        private static bool _lastLoading;
        private static bool _lastErrorSheet;
        private static bool _lastAdv;
        private static string _lastExamReadySig = "";
        private static int _watchTick;

        internal static bool IsAlive
        {
            get
            {
                long last = Interlocked.Read(ref LastFrameUtcTicks);
                if (last == 0) return false;
                return (DateTime.UtcNow.Ticks - last) < TimeSpan.FromSeconds(5).Ticks;
            }
        }

        private void Update()
        {
            Interlocked.Increment(ref FrameCounter);
            Interlocked.Exchange(ref LastFrameUtcTicks, DateTime.UtcNow.Ticks);
            ProduceFormation.PollRecommendation();
            try
            {
                PvpBridge.PollApply();
            }
            catch (Exception e)
            {
                BridgePlugin.SharedLog?.LogWarning(
                    "PvpBridge.PollApply failed: " + (e.InnerException?.Message ?? e.Message));
            }

            if (string.IsNullOrEmpty(CachedAppVersion))
            {
                try { CachedAppVersion = Application.version ?? ""; } catch { }
            }
            if (string.IsNullOrEmpty(CachedMasterHash))
            {
                try { CachedMasterHash = Campus.Common.Master.MasterManager.MasterVersion ?? ""; } catch { }
            }

            var srv = BridgePlugin.Server;
            if (srv == null) return;

            for (int i = 0; i < 4; i++)
            {
                if (!srv.TryDequeue(out var work)) break;
                if (DateTime.UtcNow.Ticks > work.DeadlineTicks)
                {
                    if (Interlocked.CompareExchange(ref work.State, 2, 0) == 0)
                    {
                        work.Completion.TrySetResult(BridgeServer.SerializeError(
                            work.RequestId, "not_started", "GAME_TIMEOUT", "expired while queued"));
                    }
                    continue;
                }
                if (Interlocked.CompareExchange(ref work.State, 1, 0) != 0)
                    continue;

                string respLine;
                try
                {
                    object result = BridgeDispatch.Execute(work.Method, work.Params);
                    respLine = BridgeServer.SerializeOk(work.RequestId, result);
                }
                catch (Exception e)
                {
                    respLine = BridgeServer.SerializeError(
                        work.RequestId, "dispatched", "EXEC_ERROR", e.Message);
                }
                work.State = 2;
                work.Completion.TrySetResult(respLine);
            }

            // Proactive diff event push every 4 frames (~15 Hz) — eliminates HTTP polling.
            if ((++_watchTick & 3) == 0)
            {
                PushDiffEvents(srv);
            }
        }

        private static void PushDiffEvents(BridgeServer srv)
        {
            try
            {
                var snap = GameReaders.ReadStateSnapshot();
                string screen = snap.screen ?? "";
                string topLayer = snap.topLayer ?? "";
                bool loading = snap.loading;
                bool errSheet = snap.errorSheetActive;
                bool adv = snap.advActive;

                if (loading != _lastLoading)
                {
                    _lastLoading = loading;
                    srv.BroadcastEvent("loading_changed", new { loading = loading });
                }
                if (topLayer != _lastTopLayer || snap.layersActive != _lastLayersActive || snap.sheetReady != _lastSheetReady)
                {
                    _lastTopLayer = topLayer;
                    _lastLayersActive = snap.layersActive;
                    _lastSheetReady = snap.sheetReady;
                    srv.BroadcastEvent("layer_changed", new { topLayer, snap.layersActive, snap.sheetReady });
                }
                if (errSheet != _lastErrorSheet)
                {
                    _lastErrorSheet = errSheet;
                    srv.BroadcastEvent("error_sheet", new { active = errSheet });
                }
                if (adv != _lastAdv)
                {
                    _lastAdv = adv;
                    srv.BroadcastEvent("adv_changed", new { active = adv });
                }
                if (screen != _lastScreen || snap.screenState != _lastScreenState)
                {
                    _lastScreen = screen;
                    _lastScreenState = snap.screenState;
                    srv.BroadcastEvent("state_changed", snap);
                }

                // Proactive exam turn-ready push event for zero-polling solver loops.
                if (ExamBridge.TryReadTurnReadyEvent(out var examSig, out var examPayload))
                {
                    if (examSig != _lastExamReadySig)
                    {
                        _lastExamReadySig = examSig;
                        srv.BroadcastEvent("exam_turn_ready", examPayload);
                    }
                }
                else if (_lastExamReadySig.Length > 0)
                {
                    _lastExamReadySig = "";
                }
            }
            catch { }
        }
    }
}
