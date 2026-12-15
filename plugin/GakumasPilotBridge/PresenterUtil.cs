using System;
using System.Reflection;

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

        internal static bool TryInvoke(object target, string methodName, out string error, params object[] args)
        {
            error = "";
            if (target == null) { error = "target null"; return false; }
            int argc = args != null ? args.Length : 0;
            MethodInfo match = null;
            for (var t = target.GetType(); t != null && match == null; t = t.BaseType)
            {
                try
                {
                    foreach (var m in t.GetMethods(Flags | BindingFlags.DeclaredOnly))
                    {
                        if (m.Name != methodName) continue;
                        if (m.GetParameters().Length == argc) { match = m; break; }
                    }
                }
                catch { }
            }
            if (match == null) { error = methodName + " not found"; return false; }
            try { match.Invoke(target, args); return true; }
            catch (TargetInvocationException te) { error = te.InnerException?.Message ?? te.Message; return false; }
            catch (Exception e) { error = e.Message; return false; }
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
                if (sheet is Campus.Common.ScreenLayerPresenterBase slp && slp.IsClosing) return false;
                var cv = GetSheetCommonView(sheet);
                return cv != null && cv.GetProgress() >= 0.999f;
            }
            catch { return false; }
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
        internal static bool IsBlockedByOverlay(UnityEngine.Transform target, out string blocker)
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
                    if (!ignoreParent && (!cg.interactable || !cg.blocksRaycasts))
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
                                blocker = "CampusBlocking(" + bv.gameObject.name + ")";
                                return true;
                            }
                        }
                    }
                }
                catch { }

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
                catch { }
            }
            catch { }
            return false;
        }

        internal static bool InvokeCampusButton(Campus.Common.CampusButton cb, out string detail)
        {
            detail = "";
            if (cb == null) return false;
            try
            {
                if (!cb.gameObject.activeInHierarchy || !cb.IsEnabled || cb.IsDisabled) return false;
                if (IsBlockedByOverlay(cb.transform, out var blocker))
                {
                    detail = "blocked: " + blocker + " on " + cb.gameObject.name;
                    return false;
                }
                var prop = typeof(Qua.UI.ButtonBase).GetProperty("onClickedCallback", Flags);
                if (prop != null && prop.GetValue(cb, null) is Il2CppSystem.Action cbk)
                {
                    cbk.Invoke();
                    detail = "ButtonBase.onClickedCallback on " + cb.gameObject.name;
                    return true;
                }
                var gesture = cb.GetLongTapGesture();
                if (gesture != null && gesture.onClickedCallback != null)
                {
                    gesture.onClickedCallback.Invoke();
                    detail = "LongTapGesture.onClickedCallback on " + cb.gameObject.name;
                    return true;
                }
            }
            catch (Exception e) { detail = e.Message; }
            return false;
        }
        internal static bool ClickSheetExecute(UnityEngine.Component sheet, out string detail)
        {
            detail = "";
            if (!IsSheetReady(sheet)) return false;
            var cv = GetSheetCommonView(sheet);
            return cv != null && InvokeCampusButton(cv.ExecuteButton, out detail);
        }

        internal static bool ClickSheetCancel(UnityEngine.Component sheet, out string detail)
        {
            detail = "";
            if (!IsSheetReady(sheet)) return false;
            var cv = GetSheetCommonView(sheet);
            return cv != null && InvokeCampusButton(cv.CancelButton, out detail);
        }

        internal static string DismissLoading()
        {
            try
            {
                bool active = Campus.Common.LoadingManager.IsActive;
                if (active) Campus.Common.LoadingManager.HideImmediate();
                return active ? "hid loading overlay" : "loading already idle";
            }
            catch (Exception e) { return "loading_hide failed: " + e.Message; }
        }
    }
}
