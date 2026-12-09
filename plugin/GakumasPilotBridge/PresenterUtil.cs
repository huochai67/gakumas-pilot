using System;
using System.Reflection;

namespace GakumasPilotBridge
{
    internal static class PresenterUtil
    {
        private const BindingFlags Flags =
            BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;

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

        internal static bool InvokeCampusButton(Campus.Common.CampusButton cb, out string detail)
        {
            detail = "";
            if (cb == null) return false;
            try
            {
                if (!cb.gameObject.activeInHierarchy || !cb.IsEnabled || cb.IsDisabled) return false;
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
