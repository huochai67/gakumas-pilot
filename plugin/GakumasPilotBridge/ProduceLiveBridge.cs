using System;
using System.Text.Json;
using Campus.Common;
using Campus.Live;
using Campus.OutGame;
using static GakumasPilotBridge.ActionResult;
using static GakumasPilotBridge.BridgeDispatch;

namespace GakumasPilotBridge
{
    internal static class ProduceLiveBridge
    {
        private sealed class Controls
        {
            internal int SceneId, SheetId;
            internal string Phase = "inactive", Layer = "(none)";
            internal Func<ActionResult> Input;
        }

        internal static object Read()
        {
            var v = Inspect();
            return new { phase = v.Phase, sceneId = v.SceneId, sheetId = v.SheetId, layer = v.Layer };
        }

        internal static ActionResult Act(JsonElement p)
        {
            var v = Inspect();
            if (v.SceneId == 0 || v.SceneId != Int(p, "sceneId") || v.Layer != Str(p, "expectedLayer")
                || v.SheetId != Int(p, "sheetId"))
                return Blocked("live scene, control or sheet changed: " + v.Phase);
            // A fade may start between the observation and this frame. No
            // input has been sent, so the caller can safely observe again.
            string op = Str(p, "op");
            if ((op == "show" || op == "skip") && v.Layer == "(none)" && v.Phase != op
                && (v.Phase == "show" || v.Phase == "skip" || v.Phase == "waiting"))
                return Pending("live controls transitioning");
            if (v.Input == null || v.Phase != op) return Blocked("live operation unavailable: " + v.Phase);
            return v.Input();
        }

        private static bool Ready(CampusButton b) => b != null && b.isActiveAndEnabled && b.IsEnabled && !b.IsDisabled
            && ProduceBridge.IsCanvasChainReady(b.transform) && !PresenterUtil.IsBlockedByOverlay(b.transform, out _);

        private static Controls Inspect()
        {
            var v = new Controls();
            var scene = UnityEngine.Object.FindObjectOfType<LiveScenePresenter>();
            var model = scene?._sceneModel;
            var live = scene?._liveModel;
            var playback = live?.ExecutionData;
            if (scene == null || !scene.isActiveAndEnabled || model == null || playback == null
                || !playback.IsLiveStarted || playback.IsLiveEnded || model.IsEndLive) return v;
            v.SceneId = scene.GetInstanceID();
            if (live.FixedData?.LiveFromType != LiveFromType.Produce || model.IsTutorialLive || model.IsPlayingTutorial)
            {
                v.Phase = "unsupported";
                return v;
            }

            v.Phase = "waiting";
            var layers = ScreenLayerManager.Instance;
            if (layers == null || GameReaders.DetectLoading()) return v;
            var top = layers.GetTopLayer();
            if (top != null)
            {
                // GetTopLayer returns an IScreenLayer wrapper. Resolve the
                // presenter before naming it, just as the state snapshot does.
                v.Layer = PresenterUtil.GetIl2CppTypeName(top.TryCast<Il2CppSystem.Object>());
                var sheet = top.TryCast<SimpleSheetPresenter>();
                if (sheet == null) { v.Phase = "blocked"; return v; }
                if (!PresenterUtil.IsSheetReady(sheet)) return v;
                var text = sheet._view?._description?.text ?? "";
                // StepSkip and AllSkip are distinct. Only the latter owns the
                // live-end SimpleSheet, never a story or other generic prompt.
                if (!model.IsSkipLiveConfirm || !sheet.IsShowExecuteButton || !sheet.IsShowCancelButton
                    || !(text.Contains("ライブを終了") || text.Contains("ライブをスキップ")))
                {
                    v.Phase = "blocked";
                    return v;
                }
                if (!Ready(sheet.ExecuteButton)) return v;
                v.SheetId = sheet.GetInstanceID();
                v.Phase = "confirm";
                v.Input = () => GameActions.ExecuteSheet(sheet, true);
                return v;
            }
            if (layers.HasActive || model.IsSkipLiveConfirm || model.IsSkipLive || !playback.IsPlaying
                || playback.IsPause || model.CapturingPhotoCount > 0) return v;
            var view = scene._view?.HorizontalView;
            var root = view?._uiPartsRoot;
            if (view == null || !view.isActiveAndEnabled || root == null) return v;

            // Auto-hide fades the controls without deactivating the button.
            // Set visibility explicitly so a late input cannot toggle them off.
            if (root.alpha <= 0.01f || !root.gameObject.activeInHierarchy || !root.blocksRaycasts || !root.interactable)
            {
                v.Phase = "show";
                v.Input = () =>
                {
                    view.SetUIVisible(true);
                    return Requested("show live controls");
                };
            }
            else if (Ready(view.AllSkipButton))
            {
                v.Phase = "skip";
                v.Input = () => PresenterUtil.Press(view.AllSkipButton, "live skip: ", "live skip unavailable");
            }
            return v;
        }
    }
}
