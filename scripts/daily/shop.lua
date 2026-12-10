local pilot = require("pilot")
local common = require("lib.common")

local CATALOG_NS = "daily.shop.catalog"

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
      description = "进入パック購入 (ShopList) 领取所有 price = 0 / isFree 的免费礼包；Rust SafetyGuard 强制拦截一切付费/星石消费。",
      default = true,
    },
  },
}

local function array_contains(list, target)
  if type(list) ~= "table" or not target or target == "" then
    return false
  end
  for _, v in ipairs(list) do
    if tostring(v) == tostring(target) then
      return true
    end
  end
  return false
end

local function matches_any_keyword(text, keywords)
  if type(keywords) ~= "table" or not text or text == "" then
    return false
  end
  local hay = string.lower(tostring(text))
  for _, kw in ipairs(keywords) do
    local k = tostring(kw or "")
    if k ~= "" and string.find(hay, string.lower(k), 1, true) ~= nil then
      return true
    end
  end
  return false
end

local function should_buy_daily(item, cfg)
  if item.soldOut then
    return false, "sold_out"
  end
  local name = tostring(item.name or "")
  local id = tostring(item.id or "")

  if matches_any_keyword(name, cfg.blacklist) or matches_any_keyword(id, cfg.blacklist) then
    return false, "blacklisted"
  end

  if cfg.buyAllDaily == true or cfg.dailyBuyMode == "all" then
    return true, "all"
  end

  local hit_white = array_contains(cfg.whitelist, name) or array_contains(cfg.whitelist, id)
  local hit_kw = matches_any_keyword(name, cfg.keywords)
  local mode = cfg.dailyBuyMode or "recommended"

  if mode == "recommended" then
    return item.recommended == true, "recommended"
  elseif mode == "custom" then
    if hit_white then return true, "whitelist" end
    if hit_kw then return true, "keyword" end
    return false, "not_in_custom"
  elseif mode == "recommended_plus_custom" then
    if item.recommended == true then return true, "recommended" end
    if hit_white then return true, "whitelist" end
    if hit_kw then return true, "keyword" end
    return false, "unmatched"
  end
  return item.recommended == true, "fallback_recommended"
end

local function sync_daily_catalog()
  common.goto_screen("exchange_daily")
  pilot.sleep(800)
  common.close_modals(2)
  local ex = pilot.read.exchange_items()
  local items = pilot.config.array()
  for _, it in ipairs((ex and ex.items) or {}) do
    table.insert(items, {
      id = tostring(it.id or ""),
      name = tostring(it.name or ""),
      recommended = it.recommended == true,
      soldOut = it.soldOut == true,
    })
  end
  local now = pilot.time.now_local()
  local ts = string.format("%02d:%02d:%02d", now.hour, now.minute, now.second)
  pilot.config.save(CATALOG_NS, {
    updatedAt = ts,
    count = #items,
    items = items,
  })
  pcall(common.goto_screen, "home")
  return #items, ts
end

M.run = function(ctx)
  local args = (ctx and ctx.args) or {}
  local cfg = pilot.config.from_schema(M.id, M.configSchema, args)
  local bought = {}
  local skipped = {}

  -- 1. Daily Money Exchange
  common.goto_screen("exchange_daily")
  pilot.sleep(800)
  common.close_modals(2)
  local ex = pilot.read.exchange_items()

  -- Opportunistically refresh catalog cache on every run!
  if ex and ex.items and #ex.items > 0 then
    local snap_items = pilot.config.array()
    for _, it in ipairs(ex.items) do
      table.insert(snap_items, {
        id = tostring(it.id or ""),
        name = tostring(it.name or ""),
        recommended = it.recommended == true,
        soldOut = it.soldOut == true,
      })
    end
    local now = pilot.time.now_local()
    pcall(pilot.config.save, CATALOG_NS, {
      updatedAt = string.format("%02d:%02d:%02d", now.hour, now.minute, now.second),
      count = #snap_items,
      items = snap_items,
    })
  end

  for _, item in ipairs((ex and ex.items) or {}) do
    local buy, reason = should_buy_daily(item, cfg)
    if buy then
      pilot.log(string.format("Exchanging daily item [%s]: %s", reason, tostring(item.name)))
      local res = pilot.act.exchange_buy({ itemId = item.id, name = item.name, type = "daily" })
      if res and res.message and res.message:find("exchange_requested") then
        pilot.sleep(700)
        pilot.act.sheet_confirm()
        pilot.sleep(800)
        pilot.wait.loading_done(10000)
        common.close_modals(3)
        table.insert(bought, item.name)
      end
    elseif not item.soldOut then
      table.insert(skipped, { name = item.name, reason = reason })
    end
  end

  -- 2. Weekly / Daily Free Packs in Pack Shop (`ShopList`) — SafetyGuard + C# bridge both enforce freeOnly=true, price=0.
  local free_packs = {}
  if cfg.claimWeeklyFreePack ~= false then
    common.goto_screen("shop_list")
    pilot.sleep(1000)
    pcall(pilot.wait.loading_done, 10000)
    common.close_modals(2)
    local shop = pilot.read.shop_list()
    pilot.log(string.format("Pack shop (%s): %d items", tostring(shop and shop.source or "?"), tonumber(shop and shop.count) or 0))
    for _, item in ipairs((shop and shop.items) or {}) do
      -- Strictly require `item.isFree == true` (jewel/paid packs can have Price == 0 with TotalJewelQuantity > 0!)
      local is_free = (item.isFree == true) and (tonumber(item.price) or 0) == 0
      if not item.soldOut and item.unlocked ~= false and is_free then
        pilot.log("Claiming free pack: " .. tostring(item.name))
        local res = pilot.act.shop_buy_item({ itemId = item.id, name = item.name, price = 0, freeOnly = true })
        pilot.log("shop_buy_item -> " .. tostring(res and res.message))
        if res and res.message and res.message:find("purchase_requested") then
          -- Wait for ShopProductConfirmSheetPresenter slide-in animation to settle, then confirm via click_path.
          pilot.sleep(700)
          for _ = 1, 8 do
            local st = pilot.state()
            if st.loading then
              pcall(pilot.wait.loading_done, 10000)
            elseif st.layersActive then
              local layer = tostring(st.topLayer or "")
              if layer:find("Confirm") then
                pilot.sleep(450)
                local cf = pilot.act.click_path({ path = "Canvas/UIContentArea/SheetMoveRoot/SheetRoot/Buttons/ExecuteButton" })
                if not tostring(cf and cf.message or ""):find("clicked") then
                  pilot.act.sheet_confirm()
                end
                pilot.sleep(900)
                pcall(pilot.wait.loading_done, 10000)
                break
              else
                break
              end
            end
            pilot.sleep(300)
          end
          pilot.sleep(600)
          pcall(pilot.wait.loading_done, 10000)
          common.close_modals(4)
          table.insert(bought, item.name)
          table.insert(free_packs, item.name)
        end
      end
    end
  end

  return {
    mode = cfg.dailyBuyMode,
    boughtCount = #bought,
    bought = bought,
    freePacks = free_packs,
    skippedCount = #skipped,
  }
end

local MODE_LABELS = {
  recommended = "仅买推荐项",
  recommended_plus_custom = "推荐项 + 自选",
  custom = "仅买自选/关键词",
  all = "全部购买",
}

M.ui = {
  title = "商店策略",
  subtitle = "同步游戏商品目录并可视化勾选每日兑换清单",
  icon = "shopping-bag",
  placement = "sidebar",

  render = function(ctx)
    local cfg = ctx.config or {}
    local catalog = pilot.config.read(CATALOG_NS) or { items = {}, updatedAt = "未同步" }
    local items = catalog.items or {}
    local whitelist = cfg.whitelist or {}
    local keywords = cfg.keywords or {}
    local mode = cfg.dailyBuyMode or "recommended"

    local item_rows = {}
    for _, it in ipairs(items) do
      local name = tostring(it.name or it.id or "未知商品")
      local is_selected = array_contains(whitelist, name) or array_contains(whitelist, it.id)
      local badges = {}
      if it.recommended then
        table.insert(badges, { text = "推荐", tone = "emerald" })
      end
      if it.soldOut then
        table.insert(badges, { text = "已售罄", tone = "neutral" })
      end
      if matches_any_keyword(name, cfg.blacklist) then
        table.insert(badges, { text = "黑名单排除", tone = "rose" })
      elseif matches_any_keyword(name, keywords) then
        table.insert(badges, { text = "关键词命中", tone = "sky" })
      end
      table.insert(item_rows, {
        type = "toggle",
        label = name,
        subtitle = it.id ~= "" and ("ID: " .. tostring(it.id)) or nil,
        checked = is_selected,
        badges = badges,
        action = "toggle_whitelist",
        payload = { name = name },
      })
    end

    local kw_rows = {}
    for _, kw in ipairs(keywords) do
      table.insert(kw_rows, {
        type = "button",
        label = tostring(kw) .. "  ×",
        tone = "sky",
        action = "remove_keyword",
        payload = { keyword = tostring(kw) },
      })
    end

    return {
      type = "column",
      children = {
        {
          type = "grid",
          columns = 4,
          children = {
            { type = "stat", label = "当前购买模式", value = MODE_LABELS[mode] or mode, tone = "rose" },
            { type = "stat", label = "已同步商品", value = tostring(#items), sub = "最近同步: " .. tostring(catalog.updatedAt or "未同步"), tone = "sky" },
            { type = "stat", label = "白名单商品", value = tostring(#whitelist), sub = "精确匹配列表", tone = "emerald" },
            { type = "stat", label = "关键词规则", value = tostring(#keywords), sub = "模糊包含匹配", tone = "violet" },
          },
        },
        {
          type = "card",
          title = "购买模式与快捷操作",
          subtitle = "修改立即保存至 config/daily.shop.json",
          children = {
            {
              type = "select",
              label = "每日兑换购买模式",
              value = mode,
              action = "set_mode",
              options = {
                { value = "recommended", label = "仅买推荐项" },
                { value = "recommended_plus_custom", label = "推荐项 + 自选" },
                { value = "custom", label = "仅买自选/关键词" },
                { value = "all", label = "全部购买" },
              },
            },
            { type = "divider" },
            {
              type = "row",
              children = {
                {
                  type = "button",
                  label = "从游戏同步商品列表",
                  tone = "sky",
                  action = "sync_catalog",
                  needsGame = true,
                  exclusive = true,
                },
                {
                  type = "button",
                  label = "立即执行商店采购",
                  tone = "rose",
                  action = "run_now",
                  needsGame = true,
                  exclusive = true,
                },
                {
                  type = "button",
                  label = "勾选全部推荐项",
                  tone = "emerald",
                  action = "select_recommended",
                },
                {
                  type = "button",
                  label = "清空自选白名单",
                  tone = "amber",
                  action = "clear_whitelist",
                },
              },
            },
          },
        },
        {
          type = "card",
          title = "每日兑换所商品清单",
          subtitle = #items > 0
            and "打开开关即可将商品加入白名单（配合「仅买自选」或「推荐项 + 自选」生效）"
            or "尚未同步商品目录，请先连接游戏并点击上方「从游戏同步商品列表」",
          badge = tostring(#items) .. " 项",
          tone = #items > 0 and "emerald" or "amber",
          children = #items > 0 and {
            { type = "list", items = item_rows },
          } or {
            {
              type = "notice",
              tone = "sky",
              title = "如何获取当前商品列表？",
              text = "连接游戏桥后点击「从游戏同步商品列表」，脚本会自动进入每日兑换所读取全部在售道具并生成下方开关；每次正常跑 daily/shop.lua 时也会自动顺带刷新。",
            },
          },
        },
        {
          type = "card",
          title = "模糊关键词匹配",
          subtitle = "任意商品名包含下方关键词即自动购买（点击标签可移除）",
          children = {
            {
              type = "input",
              placeholder = "例如：ノート、マニー、ドリンク…",
              action = "add_keyword",
              actionLabel = "添加关键词",
            },
            #kw_rows > 0
              and { type = "row", children = kw_rows }
              or { type = "text", text = "暂未设置关键词规则。" },
          },
        },
      },
    }
  end,

  on_action = function(_ctx, action, payload)
    local cfg = pilot.config.from_schema(M.id, M.configSchema)

    if action == "set_mode" then
      cfg.dailyBuyMode = tostring(payload.value or "recommended")
      pilot.config.save(M.id, cfg)
      return { message = "购买模式已切换为: " .. (MODE_LABELS[cfg.dailyBuyMode] or cfg.dailyBuyMode), tone = "success" }
    end

    if action == "toggle_whitelist" then
      local name = tostring(payload.name or "")
      local checked = payload.checked == true
      local next_list = pilot.config.array()
      for _, v in ipairs(cfg.whitelist or {}) do
        if tostring(v) ~= name then
          table.insert(next_list, v)
        end
      end
      if checked and name ~= "" then
        table.insert(next_list, name)
      end
      cfg.whitelist = next_list
      pilot.config.save(M.id, cfg)
      return {
        message = checked and ("已加入白名单: " .. name) or ("已移出白名单: " .. name),
        tone = "info",
      }
    end

    if action == "select_recommended" then
      local catalog = pilot.config.read(CATALOG_NS) or { items = {} }
      local next_list = pilot.config.array()
      local seen = {}
      for _, v in ipairs(cfg.whitelist or {}) do
        seen[tostring(v)] = true
        table.insert(next_list, v)
      end
      local added = 0
      for _, it in ipairs(catalog.items or {}) do
        if it.recommended and it.name and not seen[tostring(it.name)] then
          seen[tostring(it.name)] = true
          table.insert(next_list, tostring(it.name))
          added = added + 1
        end
      end
      cfg.whitelist = next_list
      pilot.config.save(M.id, cfg)
      return { message = string.format("已追加 %d 项推荐商品至白名单", added), tone = "success" }
    end

    if action == "clear_whitelist" then
      cfg.whitelist = pilot.config.array()
      pilot.config.save(M.id, cfg)
      return { message = "已清空自选白名单", tone = "info" }
    end

    if action == "add_keyword" then
      local kw = tostring(payload.value or ""):gsub("^%s+", ""):gsub("%s+$", "")
      if kw == "" then
        return { message = "关键词不能为空", tone = "error" }
      end
      local next_kw = pilot.config.array()
      for _, v in ipairs(cfg.keywords or {}) do
        if tostring(v) == kw then
          return { message = "关键词已存在: " .. kw, tone = "info" }
        end
        table.insert(next_kw, v)
      end
      table.insert(next_kw, kw)
      cfg.keywords = next_kw
      pilot.config.save(M.id, cfg)
      return { message = "已添加关键词: " .. kw, tone = "success" }
    end

    if action == "remove_keyword" then
      local kw = tostring(payload.keyword or "")
      local next_kw = pilot.config.array()
      for _, v in ipairs(cfg.keywords or {}) do
        if tostring(v) ~= kw then
          table.insert(next_kw, v)
        end
      end
      cfg.keywords = next_kw
      pilot.config.save(M.id, cfg)
      return { message = "已移除关键词: " .. kw, tone = "info" }
    end

    if action == "sync_catalog" then
      local count, ts = sync_daily_catalog()
      return {
        message = string.format("已同步 %d 项每日兑换所商品 (%s)", count, ts),
        tone = count > 0 and "success" or "error",
      }
    end

    if action == "run_now" then
      local res = M.run({ args = {} })
      return {
        message = string.format("商店采购完成，共购买 %d 件商品", res.boughtCount or 0),
        tone = "success",
        result = res,
      }
    end

    return { message = "未知操作: " .. tostring(action), tone = "error" }
  end,
}

return M
