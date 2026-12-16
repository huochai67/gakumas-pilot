local pilot = require("pilot")
local exchange = require("lib.exchange")

local M = {
  id = "events.exchange",
  name = "活动兑换所",
  description = "按优先级逐件兑换活动商品。未填写兑换所 ID 或商品清单时不执行。",
  configSchema = {
    {
      key = "exchangeId", type = "string", default = "",
      label = "活动兑换所 ID",
      description = "填写当前活动的完整兑换所 ID，不匹配时停止。",
    },
    {
      key = "priority", type = "string_list", default = {},
      label = "按兑换顺序添加商品",
      description = "精确匹配商品 ID 或完整名称，同名商品请用 ID。不会兑换清单外的商品。",
      placeholder = "输入商品 ID 或完整名称后回车添加…",
    },
    {
      key = "reserve", type = "integer", default = 0, min = 0,
      label = "保留活动货币数量",
      description = "对每种兑换货币分别保留，不足时跳过该商品。",
    },
    {
      key = "buyUntilLimit", type = "boolean", default = false,
      label = "买到兑换上限",
      description = "默认每种商品只兑换一次。开启后按剩余限额和可用余额逐件兑换；不限次商品仍只兑换一次。",
    },
  },
}

function M.run(ctx)
  return exchange.run(pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args))
end

return M
