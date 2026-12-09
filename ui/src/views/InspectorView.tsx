import { useState } from "react";
import { Activity, Pause, Play, Send, Trash2, Wrench } from "lucide-react";
import { api, BridgeEvent } from "../api";
import { Badge, Card, CardHeader } from "../components/ui";

interface InspectorViewProps {
  events: BridgeEvent[];
  connected: boolean;
  onClearEvents: () => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

const PRESETS = [
  { label: "state", method: "state", params: "{}" },
  { label: "produce_state", method: "produce_state", params: "{}" },
  { label: "exam_state", method: "exam_state", params: "{}" },
  { label: "daily_state", method: "daily_state", params: "{}" },
  { label: "layout", method: "layout", params: "{}" },
  { label: "produce_options", method: "produce_options", params: "{}" },
];

export function InspectorView({
  events,
  connected,
  onClearEvents,
  notify,
}: InspectorViewProps) {
  const [paused, setPaused] = useState(false);
  const [kindFilter, setKindFilter] = useState<string>("all");
  const [callMethod, setCallMethod] = useState("state");
  const [callParams, setCallParams] = useState("{}");
  const [callResult, setCallResult] = useState("");
  const [sending, setSending] = useState(false);

  const kinds = Array.from(new Set(events.map((e) => e.kind))).slice(0, 6);
  const visibleEvents = (paused ? [] : events).filter((e) =>
    kindFilter === "all" ? true : e.kind === kindFilter,
  );

  const handleCall = async (method = callMethod, paramsText = callParams) => {
    setSending(true);
    try {
      const parsed = JSON.parse(paramsText || "{}");
      const res = await api.callBridge(method, parsed);
      setCallResult(JSON.stringify(res, null, 2));
    } catch (e) {
      const msg = String(e);
      setCallResult(`ERROR: ${msg}`);
      notify(`原语调用失败: ${msg}`, "error");
    } finally {
      setSending(false);
    }
  };

  return (
    <div className="grid h-full grid-cols-1 gap-5 lg:grid-cols-12">
      {/* Live NDJSON Push Stream */}
      <Card className="flex flex-col overflow-hidden lg:col-span-6">
        <CardHeader
          title="实时推送事件流 (NDJSON)"
          subtitle="桥接主动推送 state_changed / exam_turn_ready / error_sheet"
          icon={<Activity className="h-4 w-4 text-emerald-400" />}
          action={
            <div className="flex items-center gap-1.5">
              <button
                onClick={() => setPaused((p) => !p)}
                className="inline-flex items-center gap-1 rounded-lg border border-white/[0.08] bg-white/[0.04] px-2.5 py-1 text-[11px] text-zinc-200 hover:bg-white/[0.08]"
              >
                {paused ? <Play className="h-3 w-3" /> : <Pause className="h-3 w-3" />}
                {paused ? "恢复" : "暂停"}
              </button>
              <button
                onClick={onClearEvents}
                className="rounded-lg border border-white/[0.08] bg-white/[0.04] p-1.5 text-zinc-400 hover:text-zinc-200"
                title="清空事件流"
              >
                <Trash2 className="h-3.5 w-3.5" />
              </button>
            </div>
          }
        />

        {/* Kind Filter Pills */}
        <div className="flex flex-wrap items-center gap-1.5 border-b border-white/[0.06] px-4 py-2">
          <button
            onClick={() => setKindFilter("all")}
            className={`rounded-full px-2.5 py-0.5 text-[11px] ${
              kindFilter === "all"
                ? "bg-rose-500/20 text-rose-200"
                : "bg-white/[0.04] text-zinc-400 hover:text-zinc-200"
            }`}
          >
            全部 ({events.length})
          </button>
          {kinds.map((k) => (
            <button
              key={k}
              onClick={() => setKindFilter(k)}
              className={`rounded-full px-2.5 py-0.5 font-mono text-[11px] ${
                kindFilter === k
                  ? "bg-indigo-500/25 text-indigo-200"
                  : "bg-white/[0.04] text-zinc-400 hover:text-zinc-200"
              }`}
            >
              {k}
            </button>
          ))}
        </div>

        <div className="flex-1 space-y-1.5 overflow-auto p-3 font-mono text-[11px]">
          {visibleEvents.length === 0 && (
            <div className="py-12 text-center text-zinc-500">
              {paused ? "事件流已暂停" : "暂无推送事件，连接游戏桥后自动实时显示"}
            </div>
          )}
          {visibleEvents.map((ev) => (
            <div
              key={`${ev.seq}-${ev.tsMs}`}
              className="rounded-xl border border-white/[0.06] bg-black/30 p-2.5"
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <span className="text-rose-400">#{ev.seq}</span>
                  <Badge tone={ev.kind === "exam_turn_ready" ? "indigo" : "emerald"}>
                    {ev.kind}
                  </Badge>
                </div>
                <span className="text-[10px] text-zinc-500">
                  {new Date(ev.tsMs).toLocaleTimeString("zh-CN")}
                </span>
              </div>
              <div className="mt-1.5 break-all text-zinc-400">
                {JSON.stringify(ev.payload)}
              </div>
            </div>
          ))}
        </div>
      </Card>

      {/* Guarded RPC Playground */}
      <Card className="flex flex-col overflow-hidden lg:col-span-6">
        <CardHeader
          title="受护栏保护的原语直调台"
          subtitle="所有写入指令强制经过 Rust SafetyGuard 审核"
          icon={<Wrench className="h-4 w-4 text-rose-400" />}
          action={
            <Badge tone={connected ? "emerald" : "neutral"} dot>
              {connected ? "Bridge Ready" : "未连接"}
            </Badge>
          }
        />

        <div className="flex flex-1 flex-col gap-3 overflow-hidden p-4">
          {/* Quick Preset Chips */}
          <div className="flex flex-wrap gap-1.5">
            {PRESETS.map((p) => (
              <button
                key={p.label}
                onClick={() => {
                  setCallMethod(p.method);
                  setCallParams(p.params);
                  if (connected) handleCall(p.method, p.params);
                }}
                className="rounded-lg border border-white/[0.08] bg-white/[0.03] px-2.5 py-1 font-mono text-[11px] text-zinc-300 hover:border-rose-500/40 hover:bg-rose-500/10 hover:text-rose-200"
              >
                {p.label}
              </button>
            ))}
          </div>

          <div className="flex gap-2">
            <input
              value={callMethod}
              onChange={(e) => setCallMethod(e.target.value)}
              placeholder="bridge method (e.g. state, find, produce_state)"
              className="flex-1 rounded-xl border border-white/[0.09] bg-black/35 px-3 py-2 font-mono text-xs text-zinc-100 outline-none focus:border-rose-500/50"
            />
            <button
              disabled={sending || !connected}
              onClick={() => handleCall()}
              className="inline-flex items-center gap-1.5 rounded-xl bg-rose-600 px-4 py-2 text-xs font-semibold text-white hover:bg-rose-500 disabled:opacity-40"
            >
              <Send className="h-3.5 w-3.5" /> 发送
            </button>
          </div>

          <textarea
            value={callParams}
            onChange={(e) => setCallParams(e.target.value)}
            rows={3}
            placeholder='{"pattern": "SkipButton"}'
            className="rounded-xl border border-white/[0.09] bg-black/35 p-3 font-mono text-xs text-zinc-200 outline-none focus:border-rose-500/50"
          />

          <pre className="flex-1 overflow-auto rounded-xl border border-white/[0.07] bg-[#080a0f] p-3.5 font-mono text-[11.5px] leading-relaxed text-zinc-300">
            {callResult || "// 点击上方快捷原语或输入 method 后发送"}
          </pre>
        </div>
      </Card>
    </div>
  );
}
