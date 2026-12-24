import { useRef, useState } from "react";
import {
  Code2,
  FolderOpen,
  Play,
  RefreshCw,
  Save,
  Terminal,
} from "lucide-react";
import { LuaRunOutput, ScriptEntry } from "../api";
import { LuaEditor, type LuaEditorHandle } from "../components/LuaEditor";
import { Badge, Card, CardHeader } from "../components/ui";

interface LuaStudioViewProps {
  scripts: ScriptEntry[];
  selectedScript: string;
  editorCode: string;
  dirty: boolean;
  busy: boolean;
  luaOutput: LuaRunOutput | null;
  luaError: string | null;
  snapshot: string | null;
  onSnapshot: (json: string | null) => void;
  onSelectScript: (relPath: string) => void;
  onChangeCode: (next: string) => void;
  onSave: (draftName: string) => Promise<void>;
  onRun: () => Promise<void>;
  onEval: (code: string) => Promise<void>;
  onReloadList: () => Promise<void>;
}

const GROUP_LABELS: Record<string, string> = {
  produce: "培育与考试",
  daily: "日常",
  events: "限时活动",
  lib: "公共模块",
  types: "类型定义",
};

export function LuaStudioView({
  scripts,
  selectedScript,
  editorCode,
  dirty,
  busy,
  luaOutput,
  luaError,
  snapshot,
  onSnapshot,
  onSelectScript,
  onChangeCode,
  onSave,
  onRun,
  onEval,
  onReloadList,
}: LuaStudioViewProps) {
  const [outTab, setOutTab] = useState<"logs" | "json">("logs");
  const editor = useRef<LuaEditorHandle>(null);
  const [selected, setSelected] = useState(false);
  const [fileError, setFileError] = useState("");
  const [draftName, setDraftName] = useState("");
  const offline = snapshot !== null;

  const evaluate = async () => {
    const code = selected ? editor.current?.selectedCode() : editorCode;
    if (!code?.trim()) return;
    setOutTab("json");
    await onEval(code);
  };

  const grouped = scripts.reduce<Record<string, ScriptEntry[]>>((acc, s) => {
    const key = s.category || "other";
    (acc[key] ||= []).push(s);
    return acc;
  }, {});

  const groupOrder = new Set(["events", "daily", "produce", "lib", ...Object.keys(grouped)]);

  return (
    <div className="grid h-full grid-cols-1 gap-4 lg:grid-cols-12">
      {/* Script Explorer */}
      <Card className="flex flex-col overflow-hidden lg:col-span-3">
        <CardHeader
          title="脚本目录"
          icon={<FolderOpen className="h-4 w-4 text-amber-400" />}
          action={
            <button
              onClick={onReloadList}
              className="rounded-lg border border-white/[0.08] bg-white/[0.03] p-1.5 text-zinc-300 hover:bg-white/[0.08]"
              title="刷新脚本列表"
            >
              <RefreshCw className="h-3.5 w-3.5" />
            </button>
          }
        />
        <div className="flex-1 space-y-4 overflow-auto p-3">
          <button className="w-full rounded-lg border border-dashed border-indigo-400/40 px-3 py-2 text-xs text-indigo-200 hover:bg-indigo-500/10"
            onClick={() => { setDraftName(""); onSelectScript(""); }}>
            + 新建活动草稿
          </button>
          {[...groupOrder].map((cat) => {
            const list = grouped[cat];
            if (!list || list.length === 0) return null;
            return (
              <div key={cat}>
                <div title={cat + "/"} className="mb-1.5 px-2 text-xs font-medium text-zinc-400">
                  {GROUP_LABELS[cat] || cat}
                </div>
                <div className="space-y-0.5">
                  {list.map((s) => {
                    const active = s.relPath === selectedScript;
                    return (
                      <button
                        key={s.relPath}
                        aria-current={active || undefined}
                        title={s.relPath}
                        onClick={() => { if (!active) onSelectScript(s.relPath); }}
                        className={`flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-left font-mono text-xs transition ${
                          active
                            ? "bg-rose-500/20 font-medium text-rose-200 ring-1 ring-rose-500/35"
                            : "text-zinc-400 hover:bg-white/[0.05] hover:text-zinc-200"
                        }`}
                      >
                        <span className="truncate">{s.relPath.split("/").slice(1).join("/") || s.relPath}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            );
          })}
        </div>
      </Card>

      {/* Editor + Output Pane */}
      <div className="flex min-h-0 flex-col gap-3 lg:col-span-9">
        <Card className="flex flex-wrap items-center justify-between gap-2 px-4 py-2.5">
          <div className="flex items-center gap-2 min-w-0">
            <Code2 className="h-4 w-4 shrink-0 text-rose-400" />
            {selectedScript ? (
              <span className="truncate font-mono text-xs font-medium text-zinc-200">{selectedScript}</span>
            ) : (
              <label className="flex items-center gap-1 font-mono text-xs text-zinc-300">
                events/
                <input className="w-32 rounded bg-black/30 px-2 py-1" aria-label="活动文件名"
                  value={draftName} onChange={(e) => setDraftName(e.target.value)} placeholder="活动文件名" />
                .lua
              </label>
            )}
            {dirty && <Badge tone="amber">未保存 · Ctrl+S</Badge>}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <label className="flex cursor-pointer items-center gap-1.5 text-xs text-zinc-300">
              <input type="checkbox" checked={offline} className="accent-indigo-500"
                onChange={(e) => { setFileError(""); onSnapshot(e.target.checked ? "{}" : null); }} />
              离线快照
            </label>
            <button
              onClick={() => onSave(draftName)}
              title="保存并重新加载脚本 (Ctrl+S)"
              className="inline-flex items-center gap-1.5 rounded-lg border border-white/[0.1] bg-white/[0.04] px-3 py-1.5 text-xs font-medium text-zinc-200 hover:bg-white/[0.09]"
            >
              <Save className="h-3.5 w-3.5" /> 保存
            </button>
            <button
              disabled={busy || offline || dirty || !selectedScript}
              title={offline ? "离线时仅可调试选段或全文" : dirty ? "请先保存脚本" : "运行磁盘中的任务"}
              onClick={() => { setOutTab("logs"); onRun(); }}
              className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-emerald-500 disabled:opacity-40"
            >
              <Play className="h-3.5 w-3.5 fill-current" /> 运行任务
            </button>
            <button
              disabled={busy || !editorCode.trim()}
              onClick={evaluate}
              className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-rose-500 disabled:opacity-40"
            >
              <Terminal className="h-3.5 w-3.5" />
              {offline ? "离线" : "在线"}{selected ? "执行选段" : "执行全文"}
            </button>
          </div>
        </Card>

        <div className="grid min-h-[255px] flex-1 gap-3" style={{ gridTemplateColumns: offline ? "minmax(0, 2fr) minmax(210px, 1fr)" : "minmax(0, 1fr)" }}>
          <LuaEditor key={selectedScript} ref={editor} value={editorCode} onChange={onChangeCode}
            onSave={() => onSave(draftName)} onSelection={setSelected} />
          {offline && (
            <Card className="flex min-h-0 flex-col overflow-hidden">
              <CardHeader title="离线快照" subtitle="仅读取 JSON，不调用游戏或写入配置"
                action={
                  <label className="cursor-pointer text-xs text-indigo-300 hover:text-indigo-100">
                    导入
                    <input type="file" accept=".json,application/json" className="hidden"
                      onChange={async (e) => {
                        const file = e.target.files?.[0];
                        e.target.value = "";
                        if (!file) return;
                        try {
                          const text = await file.text();
                          JSON.parse(text);
                          setFileError("");
                          onSnapshot(text);
                        } catch (error) { setFileError(String(error)); }
                      }} />
                  </label>
                } />
              {fileError && <p className="px-3 text-xs text-rose-300">{fileError}</p>}
              <textarea className="min-h-0 flex-1 resize-none bg-black/30 p-3 font-mono text-xs text-zinc-200"
                aria-label="离线快照 JSON" spellCheck={false} value={snapshot}
                onChange={(e) => { setFileError(""); onSnapshot(e.target.value); }} />
            </Card>
          )}
        </div>

        {/* Output Drawer */}
        {(luaOutput || luaError) && <Card className="flex max-h-52 flex-col overflow-hidden">
          <div className="flex items-center justify-between border-b border-white/[0.06] px-4 py-2">
            <div className="flex items-center gap-2">
              <Terminal className="h-3.5 w-3.5 text-emerald-400" />
              <span className="text-xs font-semibold text-zinc-300">
                输出 {luaOutput ? `· ${luaOutput.script}` : ""}
              </span>
            </div>
            {luaOutput && <div className="flex shrink-0 rounded-lg border border-white/[0.08] bg-black/30 p-0.5 text-[11px]">
              <button
                onClick={() => setOutTab("logs")}
                className={`rounded-md px-2.5 py-0.5 ${
                  outTab === "logs" ? "bg-white/10 text-zinc-100" : "text-zinc-400"
                }`}
              >
                日志 ({luaOutput?.logs.length ?? 0})
              </button>
              <button
                onClick={() => setOutTab("json")}
                className={`rounded-md px-2.5 py-0.5 ${
                  outTab === "json" ? "bg-white/10 text-zinc-100" : "text-zinc-400"
                }`}
              >
                返回值 JSON
              </button>
            </div>}
          </div>
          <pre className="flex-1 overflow-auto bg-[#080a0f] p-3 font-mono text-[11.5px] leading-relaxed text-zinc-300">
            {luaError ? <span className="whitespace-pre-wrap text-rose-300">{luaError}</span>
              : luaOutput && (outTab === "logs"
                ? luaOutput.logs.join("\n") || "(无日志)"
                : JSON.stringify(luaOutput.result, null, 2))}
          </pre>
        </Card>}
      </div>
    </div>
  );
}
