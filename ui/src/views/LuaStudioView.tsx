import { useState } from "react";
import {
  Code2,
  FolderOpen,
  Play,
  RefreshCw,
  Save,
  Terminal,
} from "lucide-react";
import { LuaRunOutput, ScriptEntry } from "../api";
import { LuaEditor } from "../components/LuaEditor";
import { Badge, Card, CardHeader } from "../components/ui";

interface LuaStudioViewProps {
  scripts: ScriptEntry[];
  selectedScript: string;
  editorCode: string;
  dirty: boolean;
  busy: boolean;
  luaOutput: LuaRunOutput | null;
  onSelectScript: (relPath: string) => void;
  onChangeCode: (next: string) => void;
  onSave: () => Promise<void>;
  onRun: () => Promise<void>;
  onEval: () => Promise<void>;
  onReloadList: () => Promise<void>;
}

const GROUP_LABELS: Record<string, string> = {
  produce: "培育与考试策略 (produce/)",
  daily: "日常自动化 (daily/)",
  types: "类型定义 (types/)",
};

export function LuaStudioView({
  scripts,
  selectedScript,
  editorCode,
  dirty,
  busy,
  luaOutput,
  onSelectScript,
  onChangeCode,
  onSave,
  onRun,
  onEval,
  onReloadList,
}: LuaStudioViewProps) {
  const [outTab, setOutTab] = useState<"logs" | "json">("logs");

  const grouped = scripts.reduce<Record<string, ScriptEntry[]>>((acc, s) => {
    const key = s.category || "other";
    (acc[key] ||= []).push(s);
    return acc;
  }, {});

  const groupOrder = ["produce", "daily", "types", ...Object.keys(grouped).filter((k) => !["produce", "daily", "types"].includes(k))];

  return (
    <div className="grid h-full grid-cols-1 gap-4 lg:grid-cols-12">
      {/* Script Explorer */}
      <Card className="flex flex-col overflow-hidden lg:col-span-3">
        <CardHeader
          title="脚本目录 (scripts/)"
          subtitle="修改保存即时热重载"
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
          {groupOrder.map((cat) => {
            const list = grouped[cat];
            if (!list || list.length === 0) return null;
            return (
              <div key={cat}>
                <div className="mb-1.5 px-2 text-[10px] font-semibold uppercase tracking-wider text-zinc-500">
                  {GROUP_LABELS[cat] || cat}
                </div>
                <div className="space-y-0.5">
                  {list.map((s) => {
                    const active = s.relPath === selectedScript;
                    return (
                      <button
                        key={s.relPath}
                        onClick={() => onSelectScript(s.relPath)}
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
            <span className="truncate font-mono text-xs font-medium text-zinc-200">
              {selectedScript}
            </span>
            {dirty && <Badge tone="amber">未保存 · Ctrl+S</Badge>}
          </div>

          <div className="flex items-center gap-2">
            <button
              onClick={onSave}
              className="inline-flex items-center gap-1.5 rounded-lg border border-white/[0.1] bg-white/[0.04] px-3 py-1.5 text-xs font-medium text-zinc-200 hover:bg-white/[0.09]"
            >
              <Save className="h-3.5 w-3.5" /> 保存热重载
            </button>
            <button
              disabled={busy}
              onClick={onRun}
              className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-emerald-500 disabled:opacity-40"
            >
              <Play className="h-3.5 w-3.5 fill-current" /> 运行脚本
            </button>
            <button
              disabled={busy}
              onClick={onEval}
              className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-rose-500 disabled:opacity-40"
            >
              <Terminal className="h-3.5 w-3.5" /> Eval 片段
            </button>
          </div>
        </Card>

        <div className="min-h-[280px] flex-1">
          <LuaEditor value={editorCode} onChange={onChangeCode} onSave={onSave} />
        </div>

        {/* Output Drawer */}
        <Card className="flex max-h-52 flex-col overflow-hidden">
          <div className="flex items-center justify-between border-b border-white/[0.06] px-4 py-2">
            <div className="flex items-center gap-2">
              <Terminal className="h-3.5 w-3.5 text-emerald-400" />
              <span className="text-xs font-semibold text-zinc-300">
                输出台 {luaOutput ? `· ${luaOutput.script}` : ""}
              </span>
            </div>
            <div className="flex rounded-lg border border-white/[0.08] bg-black/30 p-0.5 text-[11px]">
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
            </div>
          </div>
          <pre className="flex-1 overflow-auto bg-[#080a0f] p-3 font-mono text-[11.5px] leading-relaxed text-zinc-300">
            {!luaOutput
              ? "// 运行脚本或 Eval 后在此查看实时输出"
              : outTab === "logs"
                ? luaOutput.logs.join("\n") || "(无日志)"
                : JSON.stringify(luaOutput.result, null, 2)}
          </pre>
        </Card>
      </div>
    </div>
  );
}
