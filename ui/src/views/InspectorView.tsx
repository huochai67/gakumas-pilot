import { useMemo, useState } from "react";
import { Activity, Copy, MousePointer2, Pause, Play, Send, Trash2, Wrench } from "lucide-react";
import { api, BridgeEvent } from "../api";
import { Badge, Card, CardHeader } from "../components/ui";

interface InspectorViewProps {
  events: BridgeEvent[];
  connected: boolean;
  onClearEvents: () => void;
  onUseSnapshot: (json: string) => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

interface Capture {
  method: string;
  data: unknown;
  json: string;
}

interface LayoutNode {
  path: string;
  name: string;
  text: string;
  active: boolean;
  clickable?: boolean;
  interactable?: boolean;
}

const presets = ["layout", "state", "exchange_items", "mission_list", "daily_state", "produce_state", "produce_options", "exam_state"];
const button = "inline-flex items-center justify-center gap-1 rounded-lg border border-white/10 bg-white/[0.04] px-2 py-1.5 text-[11px] text-zinc-200 hover:bg-white/10 disabled:opacity-40";
const input = "min-w-0 rounded-lg border border-white/10 bg-black/30 px-3 py-2 font-mono text-xs outline-none focus:border-rose-400/60";

function changes(before: unknown, after: unknown) {
  const rows: string[] = [];
  const show = (v: unknown) => v === undefined ? "（无）" : JSON.stringify(v);
  function visit(a: unknown, b: unknown, path: string) {
    if (a === b) return;
    if (a && b && typeof a === "object" && typeof b === "object" && Array.isArray(a) === Array.isArray(b)) {
      const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
      for (const k of keys) {
        const left = Object.hasOwn(a, k) ? (a as Record<string, unknown>)[k] : undefined;
        const right = Object.hasOwn(b, k) ? (b as Record<string, unknown>)[k] : undefined;
        visit(left, right, Array.isArray(a) ? `${path}[${k}]` : `${path}.${k}`);
      }
    } else {
      rows.push(`${path}\n  - ${show(a)}\n  + ${show(b)}`);
    }
  }
  visit(before, after, "$");
  return rows.join("\n\n") || "没有字段变化";
}

function layoutNodes(value: unknown): LayoutNode[] {
  if (!value || typeof value !== "object") return [];
  const data = value as { nodes?: unknown; matches?: unknown };
  const list = data.nodes ?? data.matches;
  if (!Array.isArray(list)) return [];
  return list.filter((node) => typeof node?.path === "string" && typeof node.name === "string");
}

function luaLiteral(s: string) {
  return '"' + s.replace(/["\\\x00-\x1f]/g, (c) => "\\" + c.charCodeAt(0).toString().padStart(3, "0")) + '"';
}

export function InspectorView({ events, connected, onClearEvents, onUseSnapshot, notify }: InspectorViewProps) {
  const [tab, setTab] = useState<"nodes" | "events">("nodes");
  const [paused, setPaused] = useState<BridgeEvent[] | null>(null);
  const [kind, setKind] = useState("");
  const [method, setMethod] = useState("layout");
  const [params, setParams] = useState("{}");
  const [sending, setSending] = useState(false);
  const [current, setCurrent] = useState<Capture | null>(null);
  const [baseline, setBaseline] = useState<Capture | null>(null);
  const [compare, setCompare] = useState(false);
  const [nodes, setNodes] = useState<LayoutNode[]>([]);
  const [selected, setSelected] = useState<LayoutNode | null>(null);
  const [query, setQuery] = useState("");
  const [error, setError] = useState("");

  const filtered = useMemo(() => {
    const text = query.trim().toLowerCase();
    return text ? nodes.filter((n) => `${n.path} ${n.text}`.toLowerCase().includes(text)) : nodes;
  }, [nodes, query]);
  const diff = useMemo(() => compare && baseline && current ? changes(baseline.data, current.data) : null,
    [compare, baseline, current]);
  const stream = paused ?? events;
  const visible = kind ? stream.filter((e) => e.kind === kind) : stream;

  function capture(label: string, data: unknown) {
    setCurrent({ method: label, data, json: JSON.stringify(data, null, 2) });
    setCompare(baseline !== null);
    setError("");
    const items = layoutNodes(data);
    if (items.length || label === "layout" || label === "find") {
      setNodes(items);
      setSelected(null);
      setTab("nodes");
    }
  }

  async function call(name: string, text: string) {
    setSending(true);
    try {
      capture(name, await api.callBridge(name, JSON.parse(text || "{}")));
    } catch (e) {
      setError(String(e));
      notify(`调用 ${name} 失败：${e}`, "error");
    } finally {
      setSending(false);
    }
  }

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      notify("已复制 Lua 代码", "success");
    } catch (e) { notify(`复制失败：${e}`, "error"); }
  }

  function save() {
    if (!current) return;
    const link = document.createElement("a");
    link.href = URL.createObjectURL(new Blob([current.json], { type: "application/json" }));
    link.download = `${current.method.replace(/[^\w.-]/g, "_")}-${Date.now()}.json`;
    link.click();
    window.setTimeout(() => URL.revokeObjectURL(link.href), 1000);
  }

  return (
    <div className="grid h-full min-h-[490px] grid-cols-2 gap-4">
      <Card className="flex min-w-0 flex-col overflow-hidden">
        <div className="flex flex-wrap items-center gap-2 border-b border-white/10 p-3">
          <button className={`${button} ${tab === "nodes" ? "text-rose-300 ring-1 ring-rose-400/40" : ""}`} onClick={() => setTab("nodes")}>
            <MousePointer2 size={14} /> 控件 ({nodes.length})
          </button>
          <button className={`${button} ${tab === "events" ? "text-emerald-300 ring-1 ring-emerald-400/40" : ""}`} onClick={() => setTab("events")}>
            <Activity size={14} /> 推送事件 ({stream.length})
          </button>
          {tab === "nodes" ? (
            <button className={`${button} ml-auto`} disabled={sending || !connected} onClick={() => call("layout", '{"includeInactive":true}')}>采集控件</button>
          ) : (
            <div className="ml-auto flex gap-1">
              <button className={button} onClick={() => setPaused(paused ? null : events)}>
                {paused ? <Play size={12} /> : <Pause size={12} />}{paused ? "继续" : "暂停"}
              </button>
              <button className={button} title="清空事件" onClick={() => { onClearEvents(); setPaused(null); setKind(""); }}><Trash2 size={13} /></button>
            </div>
          )}
        </div>
        {tab === "nodes" ? <>
          <input className={`${input} m-3`} value={query} onChange={(e) => setQuery(e.target.value)} placeholder="按控件名称、路径或游戏内文案搜索" />
          <div className="min-h-0 flex-1 space-y-1 overflow-auto px-3 pb-2">
            {!filtered.length && <p className="px-2 py-10 text-center text-xs text-zinc-400">
              {nodes.length ? "没有匹配的控件" : "采集当前画面，或导入 layout 快照，选中控件即可复制 Lua。"}
            </p>}
            {filtered.map((node, i) => (
              <button key={i} onClick={() => setSelected(node)} className={`block w-full rounded-lg border px-3 py-2 text-left ${selected === node ? "border-rose-400/60 bg-rose-500/10" : "border-white/[0.05] hover:bg-white/[0.05]"}`}>
                <div className="flex items-center gap-2 text-xs">
                  <span className="truncate font-medium">{node.name}</span>
                  <span className="min-w-0 flex-1 truncate text-zinc-400">{node.text}</span>
                  <Badge tone={node.active && node.interactable ? "emerald" : "neutral"}>
                    {!node.active ? "未激活" : node.interactable ? "可交互" : node.clickable ? node.interactable === false ? "已禁用" : "按钮" : "已激活"}
                  </Badge>
                </div>
                <div className="mt-1 truncate font-mono text-[10px] text-zinc-500">{node.path}</div>
              </button>
            ))}
          </div>
          {selected && <div className="space-y-2 border-t border-white/10 bg-black/20 p-3">
            <p className="max-h-24 select-text overflow-auto break-all font-mono text-xs text-zinc-300">{selected.path}</p>
            <div className="flex flex-wrap gap-2">
              <button className={button} disabled={selected.clickable === false} onClick={() => copy(`require("lib.ui").click(${luaLiteral(selected.path)})`)}><Copy size={12} /> 点击路径</button>
              {selected.text && <button className={button} onClick={() => copy(`require("lib.ui").click_text(${luaLiteral(selected.text)})`)}><Copy size={12} /> 点击文本</button>}
              <button className={button} onClick={() => copy(`require("lib.ui").wait_for(${luaLiteral(selected.path)})`)}><Copy size={12} /> 等待出现</button>
            </div>
          </div>}
        </> : <>
          <select className={`${input} m-3`} value={kind} onChange={(e) => setKind(e.target.value)}>
            <option value="">全部事件</option>
            {[...new Set(stream.map((e) => e.kind))].map((k) => <option key={k}>{k}</option>)}
          </select>
          <div className="flex-1 space-y-2 overflow-auto px-3 pb-3 font-mono text-[11px]">
            {!visible.length && <p className="py-10 text-center text-zinc-400">暂无推送事件</p>}
            {visible.map((ev) => (
              <div key={`${ev.seq}-${ev.tsMs}`} className="space-y-2 rounded-xl border border-white/[0.06] bg-black/30 p-2.5">
                <div className="flex items-center gap-2"><span className="text-rose-400">#{ev.seq}</span><Badge>{ev.kind}</Badge>
                  <span className="ml-auto text-zinc-500">{new Date(ev.tsMs).toLocaleTimeString("zh-CN")}</span></div>
                <div className="break-all text-zinc-400">{JSON.stringify(ev.payload)}</div>
              </div>
            ))}
          </div>
        </>}
      </Card>

      <Card className="flex min-w-0 flex-col overflow-hidden">
        <CardHeader title="原语与快照" subtitle="写操作经 SafetyGuard 校验 · 只对比手动采集的结果"
          icon={<Wrench size={16} className="text-rose-400" />} action={<Badge tone={connected ? "emerald" : "neutral"} dot>{connected ? "已连接" : "离线"}</Badge>} />
        <div className="flex min-h-0 flex-1 flex-col gap-3 p-4">
          <div className="flex flex-wrap gap-1.5">
            {presets.map((name) => <button key={name} className={`${button} font-mono`} disabled={sending} onClick={() => {
              setMethod(name); setParams("{}");
              if (connected) call(name, "{}");
            }}>{name}</button>)}
          </div>
          <div className="flex gap-2">
            <input aria-label="原语名称" className={`${input} flex-1`} value={method} onChange={(e) => setMethod(e.target.value)} />
            <button className={`${button} bg-rose-600 px-4 hover:bg-rose-500`} disabled={sending || !connected || !method.trim()} onClick={() => call(method.trim(), params)}><Send size={13} /> 发送</button>
          </div>
          <textarea aria-label="原语参数 JSON" rows={2} className={input} value={params} onChange={(e) => setParams(e.target.value)} />
          <div className="flex flex-wrap gap-1.5">
            <label className={`${button} cursor-pointer`}>导入快照<input type="file" className="hidden" accept=".json,application/json" onChange={async (e) => {
              const file = e.target.files?.[0];
              e.target.value = "";
              if (!file) return;
              try { capture(file.name, JSON.parse(await file.text())); } catch (e) { setError(String(e)); }
            }} /></label>
            <button className={button} disabled={!current} onClick={save}>保存 JSON</button>
            <button className={button} disabled={!current} onClick={() => { setBaseline(current); setCompare(false); }}>设为基准</button>
            <button className={button} disabled={!current} onClick={() => current && onUseSnapshot(current.json)}>送入离线调试</button>
          </div>
          {error && <p className="break-all text-xs text-rose-300">{error}</p>}
          {current && <div className="flex items-center gap-2 text-xs text-zinc-400">
            <span className="flex-1 truncate">{baseline && `基准 ${baseline.method} → `}{current.method}</span>
            {baseline && <><button className={button} onClick={() => setCompare(!compare)}>{compare ? "看原文" : "看差异"}</button>
              <button className={button} onClick={() => { setBaseline(null); setCompare(false); }}>清除基准</button></>}
          </div>}
          <pre className="min-h-24 flex-1 select-text overflow-auto whitespace-pre-wrap break-all rounded-xl border border-white/[0.07] bg-[#080a0f] p-3.5 font-mono text-[11.5px] leading-relaxed text-zinc-300">
            {diff ?? current?.json ?? "采集一次状态并设为基准，操作游戏后再次采集，即可对比变化。"}
          </pre>
        </div>
      </Card>
    </div>
  );
}
