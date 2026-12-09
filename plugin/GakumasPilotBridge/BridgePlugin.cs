using BepInEx;
using BepInEx.Configuration;
using BepInEx.Logging;
using BepInEx.Unity.IL2CPP;
using Il2CppInterop.Runtime.Injection;

namespace GakumasPilotBridge
{
    [BepInPlugin(PluginGuid, PluginName, PluginVersion)]
    public sealed class BridgePlugin : BasePlugin
    {
        public const string PluginGuid = "dev.gakumas.pilot.bridge";
        public const string PluginName = "GakumasPilotBridge";
        public const string PluginVersion = "0.1.0";

        internal static ManualLogSource SharedLog;
        internal static BridgeServer Server;

        private ConfigEntry<string> _host;
        private ConfigEntry<int> _port;

        public override void Load()
        {
            SharedLog = Log;
            _host = Config.Bind("Bridge", "Host", "127.0.0.1", "Bind IPv4 address for NDJSON TCP bridge");
            _port = Config.Bind("Bridge", "Port", 18770, "Bind TCP port for NDJSON bridge");

            ClassInjector.RegisterTypeInIl2Cpp<MainThreadPump>();
            AddComponent<MainThreadPump>();

            Server = new BridgeServer(_host.Value, _port.Value);
            Server.Start();

            Log.LogInfo($"{PluginName} v{PluginVersion} loaded -> tcp://{_host.Value}:{_port.Value}");
        }
    }
}
