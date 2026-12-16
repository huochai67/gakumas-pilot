import { rivalLabels, type ContestResult, type ContestState } from "../contest";
import { Badge, Card, CardHeader } from "../components/ui";

const percent = new Intl.NumberFormat("zh-CN", { style: "percent", maximumFractionDigits: 2 });

export function ContestResults({ state, result }: { state: ContestState; result?: ContestResult }) {
  return (
    <Card>
      <CardHeader title="对手胜率比较"
        subtitle={result ? `每位对手 ${result.samples.toLocaleString("zh-CN")} 场` : "点击「估算胜率」比较所有对手。"}
        action={<Badge tone="sky">我方战力 {state.ownPower.toLocaleString("zh-CN")}</Badge>} />
      <div className="overflow-x-auto px-5 py-2">
        <table className="w-full whitespace-nowrap text-right tabular-nums [&_th]:font-medium [&_th]:text-zinc-400 [&_th]:py-3 [&_td]:py-4 [&_tr>*+*]:pl-5">
          <thead>
            <tr>
              <th className="text-left">对手</th><th>战力</th>
              {state.stages.map((stage) => <th key={stage}>舞台 {stage}</th>)}
              <th>获胜场次</th><th>整场胜率</th>
            </tr>
          </thead>
          <tbody>
            {state.rivals.map((rival) => {
              const row = result?.rivals.find((r) => r.slot === rival.slot);
              return (
                <tr key={rival.slot} className="border-t border-white/[0.06]">
                  <td className="max-w-48 truncate text-left font-medium">{rivalLabels[rival.slot]} · {rival.name || "未署名"}</td>
                  <td>{rival.power.toLocaleString("zh-CN")}</td>
                  {state.stages.map((stage) => {
                    const score = row?.stages.find((s) => s.stage === stage);
                    return <td key={stage}>{score ? percent.format(score.winRate) : "—"}</td>;
                  })}
                  <td>{row && result ? `${row.wins} / ${result.samples}` : "—"}</td>
                  <td className="text-sm font-semibold text-emerald-300">{row ? percent.format(row.winRate) : "—"}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </Card>
  );
}
