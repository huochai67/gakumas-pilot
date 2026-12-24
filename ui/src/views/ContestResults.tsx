import { rivalLabels, type ContestResult, type ContestState } from "../contest";

const percent = new Intl.NumberFormat("zh-CN", { style: "percent", maximumFractionDigits: 2 });

export function ContestResults({ state, result }: { state: ContestState; result?: ContestResult }) {
  if (!result) {
    return (
      <ul className="grid grid-cols-3 gap-3">
        {state.rivals.map((rival) => (
          <li key={rival.slot} className="rounded-lg bg-white/[0.04] px-3 py-2">
            <div className="truncate" title={rival.name}>
              <span className="mr-2 text-zinc-400">{rivalLabels[rival.slot]}</span>{rival.name || "未署名"}
            </div>
            <div className="mt-1 text-xs tabular-nums text-zinc-300">战力 {rival.power.toLocaleString("zh-CN")}</div>
          </li>
        ))}
      </ul>
    );
  }

  return (
    <div className="overflow-x-auto">
      <table aria-label="对手胜率比较" className="w-full whitespace-nowrap text-right tabular-nums [&_th]:font-medium [&_th]:text-zinc-400 [&_th]:pb-2 [&_td]:py-2.5 [&_tr>*+*]:pl-3">
        <thead>
          <tr>
            <th className="text-left">对手</th><th>战力</th>
            {state.stages.map((stage) => <th key={stage}>舞台 {stage}</th>)}
            <th>获胜场次</th><th>整场胜率</th>
          </tr>
        </thead>
        <tbody>
          {state.rivals.map((rival) => {
            const row = result.rivals.find((r) => r.slot === rival.slot);
            return (
              <tr key={rival.slot} className="border-t border-white/[0.06]">
                <td title={rival.name} className="max-w-44 truncate text-left font-medium">{rivalLabels[rival.slot]} · {rival.name || "未署名"}</td>
                <td>{rival.power.toLocaleString("zh-CN")}</td>
                {state.stages.map((stage) => {
                  const score = row?.stages.find((s) => s.stage === stage);
                  return <td key={stage}>{score ? percent.format(score.winRate) : "—"}</td>;
                })}
                <td>{row ? `${row.wins} / ${result.samples}` : "—"}</td>
                <td className="text-sm font-semibold text-emerald-300">{row ? percent.format(row.winRate) : "—"}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
