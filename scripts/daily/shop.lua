local pilot = require("pilot")
local exchange = require("lib.exchange")
local nav = require("lib.nav")
local shop = require("lib.shop")

local M = {
  id = "daily.shop",
  name = "每日兑换所与免费周礼包",
  description = "自定义每日金币兑换购买规则（推荐/白名单/关键词/黑名单）与免费周礼包领取",
  configSchema = {
    {
      key = "dailyBuyMode",
      label = "每日兑换购买模式",
      type = "select",
      section = "每日兑换所",
      description = "决定自动购买哪些每日兑换商品；黑名单对所有模式均生效。",
      default = "recommended",
      options = {
        { value = "recommended", label = "仅买推荐项" },
        { value = "recommended_plus_custom", label = "推荐项 + 自选" },
        { value = "custom", label = "仅买自选白名单/关键词" },
        { value = "all", label = "全部购买" },
      },
    },
    {
      key = "buyUntilLimit",
      label = "按最大数量购买",
      type = "boolean",
      section = "每日兑换所",
      description = "每种选中的商品按剩余限额和金币余额一次买满。关闭后每种只买 1 份。不限次商品始终只买 1 份。",
      default = true,
    },
    {
      key = "whitelist",
      label = "自选白名单（精确商品名称或 ID）",
      type = "string_list",
      section = "每日兑换所",
      description = "可在左侧「商店策略」面板同步游戏商品后一键勾选，或在此手动录入。",
      placeholder = "输入商品名称或 ID 后回车添加…",
      default = {},
    },
    {
      key = "keywords",
      label = "关键词匹配（模糊包含）",
      type = "string_list",
      section = "每日兑换所",
      description = "商品名包含任意关键词即视为命中（如 ノート、ドリンク、マニー）。",
      placeholder = "输入关键词后回车添加…",
      default = {},
    },
    {
      key = "blacklist",
      label = "排除黑名单（优先跳过）",
      type = "string_list",
      section = "每日兑换所",
      description = "商品名或 ID 包含任意黑名单条目时一律跳过，优先级最高。",
      placeholder = "输入需要排除的商品名或关键词…",
      default = {},
    },
    {
      key = "claimWeeklyFreePack",
      label = "自动领取礼包商店免费周/日礼包",
      type = "boolean",
      section = "礼包商店",
      description = "仅领取已解锁且标明免费、价格为零、不消耗星石的礼包。",
      default = true,
    },
  },
}

local function matches(text, keywords)
  local hay = string.lower(text)
  for _, word in ipairs(keywords or {}) do
    local key = string.lower(tostring(word))
    if key ~= "" and hay:find(key, 1, true) then return true end
  end
  return false
end

local function selected(item, cfg)
  local name, id = item.name, item.id
  if matches(name, cfg.blacklist) or matches(id, cfg.blacklist) then return false end
  local mode = cfg.dailyBuyMode
  if cfg.buyAllDaily == true or mode == "all" then return true end
  if mode ~= "custom" and item.recommended == true then return true end
  if mode ~= "custom" and mode ~= "recommended_plus_custom" then return false end
  for _, choice in ipairs(cfg.whitelist or {}) do
    if tostring(choice) == id or (name ~= "" and tostring(choice) == name) then return true end
  end
  return matches(name, cfg.keywords)
end

local function cache_catalog(items)
  local rows = pilot.config.array()
  for i, item in ipairs(items) do
    rows[i] = {
      id = item.id, name = item.name, recommended = item.recommended == true,
      soldOut = item.soldOut == true,
    }
  end
  local now = pilot.time.now_local()
  local ts = string.format("%02d:%02d:%02d", now.hour, now.minute, now.second)
  pilot.config.save("daily.shop.catalog", { updatedAt = ts, count = #rows, items = rows })
  return ts
end

function M.run(ctx)
  local args = (ctx and ctx.args) or {}
  local sync = args.syncCatalog
  assert(sync == nil or type(sync) == "boolean", "syncCatalog 必须是布尔值")
  local snapshot = exchange.open_daily()
  local ts = cache_catalog(snapshot.items)
  if sync then
    nav.goto_screen("home")
    return { count = #snapshot.items, updatedAt = ts }
  end

  local cfg = pilot.config.from_schema(M.id, M.configSchema, args)
  local skip, ids = 0, {}
  for _, item in ipairs(snapshot.items) do
    if not item.soldOut then
      if selected(item, cfg) then ids[#ids + 1] = item.id else skip = skip + 1 end
    end
  end
  local bought = exchange.buy_daily(snapshot, ids, cfg.buyUntilLimit)
  local packs = cfg.claimWeeklyFreePack ~= false and shop.claim_free_packs() or pilot.config.array()
  for _, name in ipairs(packs) do bought[#bought + 1] = name end
  return {
    mode = cfg.dailyBuyMode,
    boughtCount = #bought,
    bought = bought,
    freePacks = packs,
    skippedCount = skip,
  }
end

return M
