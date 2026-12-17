using System;
using System.Reflection;
using Campus.Common;
using UnityEngine.EventSystems;

namespace GakumasPilotBridge
{
    internal static class PresenterUtil
    {
        private const BindingFlags Flags =
            BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;

        // Qua recycles cells. Model is the *wrapper*; GetItemModel is the row
        // currently bound to it. Sibling order and card ID are not identities.
        internal static TCell BoundCell<TView, TCell, TItem>(
            Qua.UI.ListPresenterBase<TView, TCell, TItem> list, TItem item)
            where TView : Qua.UI.ListViewBase
            where TCell : Qua.UI.ListCellPresenterBase<TItem>
            where TItem : Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase
        {
            var cells = list.Cells;
            if (cells == null) return null;
            for (int i = 0; i < cells.Count; i++)
            {
                var cell = cells[i];
                if (cell != null && cell.gameObject.activeInHierarchy && cell.GetItemModel()?.Pointer == item.Pointer)
                    return cell;
            }
            return null;
        }

        internal static object ReadModel(object presenter)
        {
            if (presenter == null) return null;
            var t = presenter.GetType();
            foreach (var name in new[] { "Model", "_model" })
            {
                try
                {
                    var p = t.GetProperty(name, Flags);
                    if (p != null) { var v = p.GetValue(presenter, null); if (v != null) return v; }
                }
                catch { }
                try
                {
                    var f = t.GetField(name, Flags);
                    if (f != null) { var v = f.GetValue(presenter); if (v != null) return v; }
                }
                catch { }
            }
            return null;
        }

        internal static T ReadModel<T>(object presenter) where T : class => ReadModel(presenter) as T;

        internal static object Member(object o, string name)
        {
            if (o == null || string.IsNullOrEmpty(name)) return null;
            for (var t = o.GetType(); t != null; t = t.BaseType)
            {
                try { var p = t.GetProperty(name, Flags | BindingFlags.DeclaredOnly); if (p != null) return p.GetValue(o, null); } catch { }
                try { var f = t.GetField(name, Flags | BindingFlags.DeclaredOnly); if (f != null) return f.GetValue(o); } catch { }
            }
            return null;
        }

        internal static object ReactiveValue(object rp) => rp == null ? null : (Member(rp, "Value") ?? rp);

        internal static Il2CppSystem.Threading.CancellationToken GetCt(UnityEngine.Component comp)
        {
            try { if (comp != null) return Campus.Common.Extensions.ComponentExtensions.GetCt(comp); } catch { }
            try { return new Il2CppSystem.Threading.CancellationTokenSource().Token; }
            catch { return Il2CppSystem.Threading.CancellationToken.None; }
        }

        internal static string GetIl2CppTypeName(object obj)
        {
            if (obj == null) return "";
            try
            {
                if (obj is Il2CppSystem.Object il2Obj)
                {
                    var t = il2Obj.GetIl2CppType();
                    if (t != null && !string.IsNullOrEmpty(t.Name)) return t.Name;
                }
            }
            catch { }
            return obj.GetType().Name;
        }

        internal static Campus.Common.SheetCommonView GetSheetCommonView(UnityEngine.Component sheet)
        {
            if (sheet == null) return null;
            try
            {
                var view = sheet.GetComponent<Campus.Common.SheetViewBase>()
                           ?? Member(sheet, "_view") as Campus.Common.SheetViewBase;
                if (view != null)
                {
                    var cv = view.CommonView ?? view._commonView;
                    if (cv != null) return cv;
                }
            }
            catch { }
            try { return sheet.GetComponentInChildren<Campus.Common.SheetCommonView>(); }
            catch { return null; }
        }

        internal static bool IsSheetReady(UnityEngine.Component sheet)
        {
            if (sheet == null) return false;
            try
            {
                if (!sheet.gameObject.activeInHierarchy) return false;
                if (sheet is ScreenLayerPresenterBase slp && slp.IsClosing) return false;
                var cv = GetSheetCommonView(sheet);
                if (cv == null || cv.GetProgress() < 0.999f) return false;

                // The animation can finish before the transition releases input.
                // Wait here, before Lua sends a single confirm/close request.
                if (!CampusBlockingManager.ExistInstance) return true;
                var blocking = CampusBlockingManager.Instance;
                if (blocking.IsBlockingActive(BlockingOrder.DialogFrontBlocking)) return false;
                if (!blocking.IsBlockingActive(BlockingOrder.DialogBackBlocking)) return true;
                var button = cv.ExecuteButton;
                if (button == null || !button.gameObject.activeInHierarchy) button = cv.CancelButton;
                return button == null || !button.gameObject.activeInHierarchy || HitsButton(button);
            }
            catch { return false; }
        }

        // Sheet checks run on Unity's main thread, including the snapshot pump.
        private static EventSystem _hitEvents;
        private static PointerEventData _hitPointer;
        private static Il2CppSystem.Collections.Generic.List<RaycastResult> _hits;

        // Sorting orders from different canvases are not a hit test. Let Unity
        // resolve the first receiver at the centre of the actual touch area.
        // RaycastAll only queries input; it never dispatches a click.
        private static bool HitsButton(CampusButton button) => HitsButton(button, out _, out _);

        private static bool HitsButton(CampusButton button, out UnityEngine.GameObject first,
            out UnityEngine.Vector2 point)
        {
            first = null;
            point = default;
            var events = EventSystem.current;
            var area = button._touchArea ?? button.GetComponent<UnityEngine.RectTransform>();
            if (events == null || area == null || !area.gameObject.activeInHierarchy) return false;
            var raycaster = area.GetComponentInParent<UnityEngine.UI.GraphicRaycaster>();
            if (raycaster == null || !raycaster.isActiveAndEnabled) return false;
            var center = area.rect.center;
            var world = area.TransformPoint(new UnityEngine.Vector3(center.x, center.y, 0));
            point = UnityEngine.RectTransformUtility.WorldToScreenPoint(raycaster.eventCamera, world);
            if (_hitEvents != events)
            {
                _hitPointer = new PointerEventData(events) { pointerId = -1 };
                _hitEvents = events;
            }
            _hitPointer.position = point;
            _hits ??= new Il2CppSystem.Collections.Generic.List<RaycastResult>();
            events.RaycastAll(_hitPointer, _hits);
            if (_hits.Count == 0) return false;
            first = _hits[0].gameObject;
            _hits.Clear();
            return first != null && first.GetComponentInParent<CampusButton>() == button;
        }

        private static bool IsBehindSheetButton(CampusBlockingView mask, UnityEngine.Transform target)
        {
            var top = ScreenLayerManager.Instance?.GetTopLayer()?.TryCast<ScreenLayerPresenterBase>();
            if (top == null || top.IsClosing || !top.gameObject.activeInHierarchy || GameReaders.DetectLoading())
                return false;
            if (!CampusBlockingManager.ExistInstance) return false;
            var manager = CampusBlockingManager.Instance;
            if (manager.IsBlockingActive(BlockingOrder.DialogFrontBlocking) ||
                !manager._blocking.TryGetValue(BlockingOrder.DialogBackBlocking, out var back) ||
                back?.TryCast<CampusBlockingPresenter>()?._view != mask)
                return false;
            var view = GetSheetCommonView(top);
            if (view == null || view.GetProgress() < 0.999f) return false;
            var button = target.GetComponent<CampusButton>();
            return button != null && (button == view.ExecuteButton || button == view.CancelButton)
                && HitsButton(button);
        }

        private static UnityEngine.Canvas ResolveEffectiveCanvas(UnityEngine.Transform t)
        {
            if (t == null) return null;
            try
            {
                var c = t.GetComponentInParent<UnityEngine.Canvas>();
                while (c != null && !c.isRootCanvas && !c.overrideSorting)
                {
                    var parent = c.transform.parent;
                    if (parent == null) break;
                    var next = parent.GetComponentInParent<UnityEngine.Canvas>();
                    if (next == null || next == c) break;
                    c = next;
                }
                return c;
            }
            catch { return null; }
        }

        private static bool IsCanvasAtOrAbove(UnityEngine.Canvas blocker, UnityEngine.Canvas target)
        {
            if (blocker == null || target == null) return false;
            try
            {
                int bLayer = UnityEngine.SortingLayer.GetLayerValueFromID(blocker.sortingLayerID);
                int tLayer = UnityEngine.SortingLayer.GetLayerValueFromID(target.sortingLayerID);
                if (bLayer != tLayer) return bLayer > tLayer;
                return blocker.sortingOrder >= target.sortingOrder;
            }
            catch { return false; }
        }

        private static bool IsBlockingCanvasInteractive(UnityEngine.Transform root)
        {
            if (root == null) return false;
            try
            {
                if (!root.gameObject.activeInHierarchy) return false;
                bool ignoreParent = false;
                for (var node = root; node != null; node = node.parent)
                {
                    var cg = node.GetComponent<UnityEngine.CanvasGroup>();
                    if (cg == null) continue;
                    if (!ignoreParent && !cg.blocksRaycasts) return false;
                    ignoreParent |= cg.ignoreParentGroups;
                }
                var gr = root.GetComponent<UnityEngine.UI.GraphicRaycaster>()
                    ?? root.GetComponentInParent<UnityEngine.UI.GraphicRaycaster>();
                if (gr != null && !gr.enabled) return false;
                return true;
            }
            catch { return false; }
        }

        /// <summary>
        /// Returns true if Unity's real UI input system would block pointer clicks to <paramref name="target"/>:
        /// inactive hierarchy, non-interactable / non-raycastable CanvasGroup, disabled GraphicRaycaster,
        /// active CampusBlockingView (DialogBackBlocking / DialogFrontBlocking) above target's Canvas,
        /// or active LoadingManager overlay above target's Canvas.
        /// Prevents duplicate API requests (e.g. Error 1001 on ExamResult CompleteResultAsync).
        /// </summary>
        internal static bool IsBlockedByOverlay(UnityEngine.Transform target, out string blocker) =>
            IsBlockedByOverlay(target, out blocker, null);

        internal static bool ResolveQualificationHit(CampusButton button, out UnityEngine.GameObject receiver,
            out UnityEngine.Vector2 point, out string blocker)
        {
            if (!HitsButton(button, out receiver, out point))
            {
                blocker = "qualification button not hit: " + (receiver?.name ?? "no receiver");
                return false;
            }
            return !IsBlockedByOverlay(button.transform, out blocker, button);
        }

        // Only the live, hit-tested qualification button may use its own interaction state.
        // A CanvasGroup's interactable flag controls Unity UI Selectables, whereas
        // CampusButton derives from Qua.UI.ButtonBase and has its own disabled state.
        private static bool IsBlockedByOverlay(UnityEngine.Transform target, out string blocker,
            CampusButton hitButton)
        {
            blocker = "";
            if (target == null) { blocker = "null target"; return true; }
            try
            {
                if (!target.gameObject.activeInHierarchy)
                {
                    blocker = "inactive";
                    return true;
                }

                bool ignoreParent = false;
                for (var node = target; node != null; node = node.parent)
                {
                    var cg = node.GetComponent<UnityEngine.CanvasGroup>();
                    if (cg == null) continue;
                    bool paperButton = hitButton != null && node == target.parent && node.name == "Button";
                    if (paperButton && !cg.isActiveAndEnabled) continue;
                    if (hitButton != null && cg.alpha < 0.99f)
                    {
                        blocker = "CanvasGroup(" + node.name + ") not visible";
                        return true;
                    }
                    if (!ignoreParent && (!cg.blocksRaycasts || (!cg.interactable && !paperButton)))
                    {
                        blocker = "CanvasGroup(" + node.name + ")";
                        return true;
                    }
                    ignoreParent |= cg.ignoreParentGroups;
                }

                var nearCanvas = target.GetComponentInParent<UnityEngine.Canvas>();
                if (nearCanvas != null)
                {
                    var gr = nearCanvas.GetComponent<UnityEngine.UI.GraphicRaycaster>();
                    if (gr != null && !gr.enabled)
                    {
                        blocker = "GraphicRaycaster(" + nearCanvas.name + ")";
                        return true;
                    }
                }

                var targetCanvas = ResolveEffectiveCanvas(target);
                if (hitButton != null && (targetCanvas == null || !targetCanvas.isActiveAndEnabled))
                {
                    blocker = "qualification canvas unavailable";
                    return true;
                }
                if (targetCanvas == null) return false;

                try
                {
                    var blockers = UnityEngine.Object.FindObjectsOfType<Campus.Common.CampusBlockingView>();
                    if (blockers != null)
                    {
                        foreach (var bv in blockers)
                        {
                            if (bv == null || bv.gameObject == null || !bv.gameObject.activeInHierarchy) continue;
                            if (target.IsChildOf(bv.transform)) continue;
                            var bc = bv._canvas ?? bv.GetComponentInParent<UnityEngine.Canvas>();
                            if (bc == null || !bc.enabled || bc == targetCanvas) continue;
                            if (!IsBlockingCanvasInteractive(bv.transform)) continue;
                            if (IsCanvasAtOrAbove(bc, targetCanvas))
                            {
                                // DialogBackBlocking shields the page underneath, not
                                // necessarily the active sheet. Never exempt the page,
                                // another sheet, or a button behind a real foreground hit.
                                if (IsBehindSheetButton(bv, target)) continue;
                                blocker = "CampusBlocking(" + bv.gameObject.name + ")";
                                return true;
                            }
                        }
                    }
                }
                catch (Exception e)
                {
                    blocker = "could not resolve foreground input: " + e.Message;
                    return true;
                }

                try
                {
                    var lm = Campus.Common.LoadingManager.Instance;
                    if (lm != null && Campus.Common.LoadingManager.IsActive && !target.IsChildOf(lm.transform))
                    {
                        var lc = (lm._canvas != null ? lm._canvas.GetComponent<UnityEngine.Canvas>() : null)
                            ?? lm.GetComponentInChildren<UnityEngine.Canvas>();
                        if (lc != null && lc.enabled && lc != targetCanvas && IsCanvasAtOrAbove(lc, targetCanvas))
                        {
                            blocker = "LoadingManager";
                            return true;
                        }
                    }
                }
                catch when (hitButton == null) { }
            }
            catch (Exception e) when (hitButton != null)
            {
                blocker = "could not verify button: " + e.Message;
                return true;
            }
            catch { }
            return false;
        }

        internal static ActionResult Press(Campus.Common.CampusButton cb, string prefix, string unavailable)
        {
            if (cb == null || !cb.gameObject.activeInHierarchy) return ActionResult.Unavailable(unavailable);
            if (!cb.IsEnabled || cb.IsDisabled) return ActionResult.Blocked("blocked: disabled " + cb.gameObject.name);
            if (IsBlockedByOverlay(cb.transform, out var blocker))
                return ActionResult.Blocked("blocked: " + blocker + " on " + cb.gameObject.name);
            string name = cb.gameObject.name;
            var callback = cb.onClickedCallback;
            if (callback != null)
            {
                callback.Invoke();
                return ActionResult.Requested(prefix + "ButtonBase.onClickedCallback on " + name);
            }
            var gestureCallback = cb.GetLongTapGesture()?.onClickedCallback;
            if (gestureCallback == null) return ActionResult.Unavailable(unavailable);
            gestureCallback.Invoke();
            return ActionResult.Requested(prefix + "LongTapGesture.onClickedCallback on " + name);
        }

        internal static bool InvokeCampusButton(Campus.Common.CampusButton cb, out string detail)
        {
            var result = Press(cb, "", "");
            detail = result.message;
            return result.status == "requested";
        }

        internal static bool ClickSheetExecute(UnityEngine.Component sheet, out string detail)
        {
            detail = "";
            if (!IsSheetReady(sheet)) return false;
            var cv = GetSheetCommonView(sheet);
            return cv != null && InvokeCampusButton(cv.ExecuteButton, out detail);
        }

        internal static ActionResult DismissLoading()
        {
            try
            {
                bool active = Campus.Common.LoadingManager.IsActive;
                if (active) Campus.Common.LoadingManager.HideImmediate();
                return active ? ActionResult.Requested("hid loading overlay") : ActionResult.Completed("loading already idle");
            }
            catch (Exception e) { return ActionResult.Failed("loading_hide failed: " + e.Message); }
        }
    }
}
