-- 0-LLM Produce Screen Handlers (Rewards, Events, Shop, Outing, Customize, DrinkMax).

local planner = require("produce.planner")
local M = {}

-- H.I.F's custom P-item picker is separate from the normal reward panel.
-- The three bags have no preview until selected. Take the first, as for bulk rewards.
M.customItemLayers = {
    CustomItemRewardSelectOverlayPresenter = {
        prompt="NoSelectRoot/NoSelectText", text="獲得するPアイテムを選択してください",
        title="SelectRoot/TapFadeRoot/RewardTitle", placeholder="アイテム/ドリンク名", button="受け取る",
    },
    CustomItemCustomizeSelectOverlayPresenter = {
        prompt="NoSelectRoot/Description", text="カスタム後を選択してください",
        title="SelectRoot/SelectDetailAfter/SelectRoot/ItemName", placeholder="アイテム", button="実行する",
        upgrade=true,
    },
}
function M.handle_custom_item(trace, layer)
    local spec = M.customItemLayers[layer]
    if not spec then return false, "未知 P 道具选择页" end
    local ui = require("lib.ui")
    local root = "Canvas/UIContentArea/ContentRoot/"
    local first = root .. "RewardListBase/SelectItemIcon"
    local take = "Canvas/FrontUIContentArea/ButtonRoot/ExecuteButton"
    local before = pilot.read.produce_state({includeDeckContext=true})
    local deck = before.deckContext
    if not before.inProgress or before.produceId ~= "produce-007" or type(deck) ~= "table"
        or type(deck.items) ~= "table" then return false, "无法核对选拔试验 P 道具" end
    local selected, submitted, title, failure, original
    if spec.upgrade then
        for _, item in ipairs(deck.items) do
            if item.id:match("^customize_pitem%-") then
                if original then return false, "不能确定要自定义的 P 道具" end
                original = item.id
            end
        end
        if not original then return false, "未找到要自定义的 P 道具" end
    end
    local function changed_item(items)
        if type(items) ~= "table" or #items ~= #deck.items + (original and 0 or 1) then return end
        local counts, added = {}
        for _, item in ipairs(deck.items) do
            if item.id ~= original then counts[item.id] = (counts[item.id] or 0) + 1 end
        end
        for _, item in ipairs(items) do
            if (counts[item.id] or 0) > 0 then
                counts[item.id] = counts[item.id] - 1
            elseif added or item.id == original or type(item.id) ~= "string" or not item.id:match("^customize_pitem%-") then
                return
            else
                added = item.id
            end
        end
        return added
    end
    local function fail(reason)
        failure = reason
        return "failed"
    end
    local result = ui.wait_until(function()
        local st = pilot.state()
        if st.loading then return end
        if st.topLayer ~= layer then
            if not submitted then return fail("P 道具选择页已变化") end
            local now = pilot.read.produce_state({includeDeckContext=true})
            if now.produceId ~= before.produceId or now.idolCardId ~= before.idolCardId then
                return fail("培育对象已变化")
            end
            if type(now.deckContext) == "table" then return changed_item(now.deckContext.items) end
            return
        end
        if submitted or not st.layersActive or st.screen ~= "ScheduleEvent" then return end
        local nodes = {}
        for _, n in ipairs(pilot.read.layout().nodes) do
            if n.active then nodes[n.path] = n end
        end
        local button, label = nodes[take], nodes[take.."/ButtonRoot/Main/Text"]
        if not button or not label or label.text ~= spec.button then return end
        local path
        if not selected then
            local prompt = nodes[root..spec.prompt]
            if not prompt or prompt.text ~= spec.text or button.interactable
                or not nodes[first] or not nodes[first].interactable then return end
            path = first
        else
            local item = nodes[root..spec.title]
            if not button.interactable or not item or type(item.text) ~= "string"
                or item.text == "" or item.text == spec.placeholder then return end
            title = item.text
            path = take
        end
        local ok, reply = ui.click(path, layer)
        if not ok then
            if not ui.path_not_ready(reply) then return fail(reply.message or reply.status) end
        elseif path == first then selected = true
        else submitted = true end
    end, 15000, "选拔试验 P 道具入手")
    if not result or failure then return false, failure or "未确认 P 道具入手，不重复领取" end
    trace:checkpoint("custom_item", {title=title, index=0, resourceId=result, originalId=original})
    return true
end

local DEFAULT_DRINK_RARITY_SCORE = {
    Ssr = 135,
    Sr = 115,
    R = 75,
    N = 35,
}

local DRINK_DUP_PENALTY = { 0, -35, -110, -180 }

local function drink_duplicate_penalty(prevCount)
    local n = math.max(0, math.floor(tonumber(prevCount) or 0))
    if n == 0 then return 0 end
    if n == 1 then return DRINK_DUP_PENALTY[2] end
    if n == 2 then return DRINK_DUP_PENALTY[3] end
    return DRINK_DUP_PENALTY[4]
end

local function mentions_trouble_penalty(text)
    if type(text) ~= "string" or text == "" then return false end
    local cleaned = text:gsub("トラブルカード以外", "")
    return cleaned:find("トラブル", 1, true) ~= nil
end

local function normalize_rarity(raw)
    local s = string.lower(tostring(raw or ""))
    if s == "legend" then return "Legend" end
    if s == "ssr" then return "Ssr" end
    if s == "sr" then return "Sr" end
    if s == "r" then return "R" end
    if s == "n" then return "N" end
    return ""
end

--- Score a produce drink by mechanical role (ScoreMult / ExtraTurn / ExtraPlay /
--- CardCreate / Draw / StaminaReduce / low-HP Stamina / scaling buffs) plus a
--- compressed rarity base (zero hardcoded drink IDs or names).
function M.score_drink(drink, cfg, ps)
    local rarityTable = (cfg and cfg.drinkRarityScore) or DEFAULT_DRINK_RARITY_SCORE
    local rawRarity = drink and drink.rarity or ""
    local norm = normalize_rarity(rawRarity)
    local tierScore = rarityTable[norm] or rarityTable[rawRarity] or DEFAULT_DRINK_RARITY_SCORE[norm] or 25

    local desc = tostring((drink and drink.description) or "")
    local bonus = 0
    local hasStrongMech = false

    -- Score multiplier / lesson value multiple (highest Top-10% human correlation)
    if desc:find("スコア上昇量増加", 1, true)
        or desc:find("パラメータ上昇量増加", 1, true)
        or desc:find("スコア上昇量", 1, true)
        or desc:find("上昇量増加", 1, true)
        or (desc:find("スコア", 1, true) and (desc:find("倍", 1, true) or desc:find("%%"))) then
        bonus = bonus + 115
        hasStrongMech = true
    end
    -- Extra turn
    if desc:find("ターン追加", 1, true)
        or desc:find("ターン延長", 1, true)
        or (desc:find("ターンを", 1, true) and desc:find("増やす", 1, true)) then
        bonus = bonus + 110
        hasStrongMech = true
    end
    -- Extra play / play count buff / re-action
    if desc:find("スキルカード使用数追加", 1, true)
        or desc:find("使用数追加", 1, true)
        or desc:find("再行動", 1, true) then
        bonus = bonus + 105
        hasStrongMech = true
    end
    -- Card create / generate / add to hand
    if desc:find("生成", 1, true)
        or desc:find("手札に加え", 1, true)
        or desc:find("スキルカードを獲得", 1, true) then
        bonus = bonus + 75
        hasStrongMech = true
    end
    -- Draw / search
    if desc:find("引く", 1, true)
        or desc:find("ドロー", 1, true)
        or desc:find("山札から", 1, true) then
        bonus = bonus + 70
        hasStrongMech = true
    end
    -- Cost 0 / stamina consumption reduction
    if desc:find("消費体力0", 1, true)
        or desc:find("消費体力減少", 1, true)
        or desc:find("消費体力半減", 1, true)
        or desc:find("消費体力を", 1, true) then
        bonus = bonus + 60
        hasStrongMech = true
    end
    -- Stamina recovery (scales strongly when HP is low; modest when healthy)
    if desc:find("体力回復", 1, true)
        or desc:find("体力を回復", 1, true)
        or (desc:find("体力", 1, true) and desc:find("回復", 1, true)) then
        local ratio = 1.0
        if ps and ps.stamina and ps.maxStamina and ps.maxStamina > 0 then
            ratio = ps.stamina / ps.maxStamina
        end
        if ratio < 0.45 then
            bonus = bonus + 95
        elseif ratio < 0.60 then
            bonus = bonus + 50
        else
            bonus = bonus + 22
        end
        hasStrongMech = true
    end
    -- High-scaling stance / archetype multipliers
    if desc:find("絶好調", 1, true)
        or desc:find("全力", 1, true)
        or desc:find("熱意", 1, true)
        or desc:find("指針", 1, true)
        or desc:find("強気", 1, true)
        or desc:find("温存", 1, true) then
        bonus = bonus + 45
        hasStrongMech = true
    end
    -- Core archetype buffs / block
    if desc:find("好調", 1, true)
        or desc:find("集中", 1, true)
        or desc:find("好印象", 1, true)
        or desc:find("やる気", 1, true)
        or desc:find("元気", 1, true) then
        bonus = bonus + 30
        hasStrongMech = true
    end
    -- In-exam card upgrade
    if desc:find("強化", 1, true) then
        bonus = bonus + 35
        hasStrongMech = true
    end
    -- Generic flat score/parameter-only drinks get a small bonus so weak stat SSRs
    -- never displace mechanical SR/R tempo drinks.
    if not hasStrongMech and (desc:find("スコア", 1, true) or desc:find("パラメータ", 1, true)) then
        bonus = bonus + 10
    end
    -- Plan-specific drinks (Sense / Logic / Anomaly) over Common
    local pt = tostring((drink and (drink.planType or drink.drinkPlanType)) or "")
    if pt == "Sense" or pt == "Logic" or pt == "Anomaly" then
        bonus = bonus + 10
    end
    if mentions_trouble_penalty(desc) then
        bonus = bonus - 25
    end

    return tierScore + bonus
end

--- Pure helper: pick `discardCount` lowest-quality drink slots to discard.
--- Applies strong duplicate decay (2nd: -35, 3rd: -110, 4th+: -180) so duplicate
--- weak SSRs are discarded before distinct high-EV mechanical drinks.
--- Returns `discardSlots` (array of 0-based `slot`), `discardedItems`, `keptItems`.
function M.pick_drinks_to_discard(items, discardCount, cfg, ps)
    items = items or {}
    local count = math.max(0, math.min(#items, math.floor(discardCount or 0)))

    local seenByKey = {}
    local scored = {}
    for i, it in ipairs(items) do
        local sc = M.score_drink(it, cfg, ps)
        local key = tostring(it.id or "")
        if key == "" then key = tostring(it.name or "") end
        if key ~= "" then
            local prev = seenByKey[key] or 0
            sc = sc + drink_duplicate_penalty(prev)
            seenByKey[key] = prev + 1
        end
        scored[#scored + 1] = {
            slot = (it.slot ~= nil) and it.slot or (i - 1),
            score = sc,
            item = it,
        }
    end

    table.sort(scored, function(a, b)
        if a.score ~= b.score then
            return a.score < b.score
        end
        return a.slot < b.slot
    end)

    local discardSlots = {}
    local discardedItems = {}
    local keptItems = {}
    for i, entry in ipairs(scored) do
        if i <= count then
            discardSlots[#discardSlots + 1] = entry.slot
            discardedItems[#discardedItems + 1] = entry
        else
            keptItems[#keptItems + 1] = entry
        end
    end
    return discardSlots, discardedItems, keptItems
end

local function format_drink_entries(entries)
    local parts = {}
    for _, e in ipairs(entries or {}) do
        local it = e.item or {}
        local rar = normalize_rarity(it.rarity)
        if rar == "" then rar = tostring(it.rarity or "?") end
        local nm = tostring(it.name or it.id or ("slot#" .. tostring(e.slot)))
        parts[#parts + 1] = string.format("[%s] %s(%.0f)", rar, nm, e.score or 0)
    end
    return table.concat(parts, ", ")
end

--- Handle an open ProduceDrinkMaxSheet by discarding the lowest-quality drink(s).
function M.handle_drink_max(cfg, ps, trace)
    local dm = pilot.read.produce_drink_max()
    for _ = 1, 3 do
        if dm and dm.active and dm.ready ~= false and #(dm.items or {}) > 0 then
            break
        end
        pilot.sleep(350)
        dm = pilot.read.produce_drink_max()
    end

    if not dm or not dm.active or dm.ready == false or #(dm.items or {}) == 0 then
        pilot.warn("[produce.drink_max] produce_drink_max unreadable/empty after retries")
        return false, "produce_drink_max unreadable/empty"
    end

    local discardCount = math.max(1, math.min(#dm.items, math.floor(dm.discardCount or 1)))
    local discardSlots, discardedItems, keptItems = M.pick_drinks_to_discard(dm.items, discardCount, cfg, ps)
    local keepSlots = {}
    for _, e in ipairs(keptItems) do
        keepSlots[#keepSlots + 1] = e.slot
    end
    table.sort(keepSlots)

    pilot.log(string.format(
        "[produce.drink_max] discarding %d/%d: %s | keeping: %s",
        #discardedItems, #dm.items,
        format_drink_entries(discardedItems),
        format_drink_entries(keptItems)
    ))

    -- ProduceDrinkMaxSheet selects the drinks to KEEP ("残す").
    -- New bridge advertises `selectionMode = "keep"` and accepts `keepIndices` directly (plus inverting `indices`).
    -- Older bridge builds select whatever `indices` are passed verbatim, so pass `keepSlots` in `indices` when `selectionMode` is absent.
    local params
    if dm.selectionMode == "keep" then
        params = {
            keepIndices = keepSlots,
            indices = discardSlots,
            index = discardSlots[1] or 0,
        }
    else
        params = {
            indices = keepSlots,
            index = keepSlots[1] or 0,
        }
    end
    local res = pilot.act.produce_drink_max_discard(params)
    if trace then
        trace:event({kind = "drink_discard", decisionId = trace:decision_id(), state = ps, offer = dm,
            discarded = discardedItems, kept = keptItems, reply = res})
    end
    local msg = tostring(res and res.message or "")
    pilot.log("[produce.drink_max] -> " .. msg)
    -- Wait briefly before checking loading_done because the DrinkMax API loading flag
    -- activates ~30-80ms after ExecuteButton is invoked.
    pilot.sleep(250)
    pcall(function() pilot.wait.loading_done(10000) end)

    local stillActive = true
    for _ = 1, 8 do
        local chk = pilot.read.produce_drink_max()
        if not chk or chk.active ~= true then
            stillActive = false
            break
        end
        pilot.sleep(300)
    end

    if stillActive then
        local failMsg = (msg ~= "") and (msg .. " (sheet still active)") or "drink max sheet still active"
        pilot.warn("[produce.drink_max] " .. failMsg)
        return false, failMsg
    end
    pcall(function() pilot.wait.loading_done(10000) end)
    pilot.sleep(350)
    return true, msg
end

local function min_held_drink_score(ps, cfg)
    if not ps or type(ps.drinks) ~= "table" or #ps.drinks == 0 then
        return nil
    end
    local seen = {}
    local minScore = nil
    for _, d in ipairs(ps.drinks) do
        local sc = M.score_drink(d, cfg, ps)
        local key = tostring(d.id or "")
        if key == "" then key = tostring(d.name or "") end
        if key ~= "" then
            local prev = seen[key] or 0
            sc = sc + drink_duplicate_penalty(prev)
            seen[key] = prev + 1
        end
        if minScore == nil or sc < minScore then
            minScore = sc
        end
    end
    return minScore
end

local function count_held_drink_copies(ps, drinkId)
    if not ps or type(ps.drinks) ~= "table" or type(drinkId) ~= "string" or drinkId == "" then
        return 0
    end
    local count = 0
    for _, d in ipairs(ps.drinks) do
        if d.id == drinkId then count = count + 1 end
    end
    return count
end

local function score_reward(r, cfg, drinkLimitWarning, ps)
    cfg = cfg or {}
    local rarityTable = cfg.rarityScore or { Legend = 55, Ssr = 40, Sr = 24, R = 12, N = 4 }
    local score = 0
    local rt = tostring(r.resourceType or "")
    local desc = tostring(r.description or "")

    if rt:find("Drink") then
        local rawDrinkRarity = (r.drinkRarity and r.drinkRarity ~= "") and r.drinkRarity or (r.cardRarity or "")
        local normDrinkRarity = normalize_rarity(rawDrinkRarity)
        local drinkId = r.drinkId or r.id or ""
        local drinkObj = {
            id = drinkId,
            name = r.name or "",
            rarity = rawDrinkRarity,
            planType = r.drinkPlanType or "",
            description = desc,
        }
        local offeredDrinkScore = M.score_drink(drinkObj, cfg, ps)
            + drink_duplicate_penalty(count_held_drink_copies(ps, drinkId))
        if normDrinkRarity ~= "" then
            -- Map mechanical drink quality (~45..300) onto the reward scale (~10..65)
            score = score + offeredDrinkScore * 0.22
        else
            score = score + (cfg.drinkBaseScore or 22) + 10
        end

        if drinkLimitWarning then
            local minHeld = min_held_drink_score(ps, cfg)
            if minHeld ~= nil then
                if offeredDrinkScore > minHeld + 20 then
                    score = score + 12
                else
                    score = score - 30
                end
            else
                score = score - 15
            end
        end
    else
        local rarity = normalize_rarity(r.cardRarity)
        if rarity == "" then rarity = tostring(r.cardRarity or "") end
        score = score + (rarityTable[rarity] or (rarity == "Legend" and 55) or 10)
        if rt:find("Item") then
            score = score + 20
        end
    end

    if r.recommended then score = score + (cfg.preferRecommendedBonus or 18) end
    if (r.cardUpgradeCount or 0) > 0 then score = score + (cfg.preferUpgradeBonus or 12) * r.cardUpgradeCount end
    if r.isNew then score = score + (cfg.preferNewBonus or 5) end
    if (r.addParameter or 0) > 0 then score = score + math.min(25, r.addParameter * 0.4) end

    -- Avoid trouble/negative descriptions (never penalize "トラブルカード以外")
    if mentions_trouble_penalty(desc) then score = score - 50 end

    return score
end

M.score_reward = score_reward

-- CardId, DrinkId and ItemId can all be aliases for the same resource.
-- A typed row wins over aliases and over the heading of a mixed offer.
local function reward_kind(r, heading)
    local rt = r.resourceType
    if not rt or rt == "" or rt == "Unknown" or rt == "Mixed" then
        local id = r.id or ""
        if id:find("^pitem_") then return "item" end
        if id:find("^pdrink_") then return "drink" end
        if id:find("^p_card%-") then return "reward" end
        rt = heading
    end
    if rt == "ProduceCard" or rt == "IdolCardProduceCard" or rt == "SupportCardProduceCard" then
        return "reward"
    end
    if rt == "ProduceItem" then return "item" end
    if rt == "ProduceDrink" then return "drink" end
    if not rt or rt == "" or rt == "Mixed" or rt == "Unknown" then
        local card = r.cardId or ""
        if card:find("^pitem_") then return "item" end
        if card ~= "" and not card:find("^pdrink_") then return "reward" end
    end
end

local function offer_kind(rw)
    local kind
    for _, r in ipairs(rw.rewards or {}) do
        local k = reward_kind(r, rw.rewardType)
        if k == "reward" then return k end
        if k == "item" then kind = k end
    end
    return kind
end

local function same_offer(a, b)
    if a.rewardType ~= b.rewardType or #a.rewards ~= #(b.rewards or {}) then return false end
    for i, r in ipairs(a.rewards) do
        local s = b.rewards[i]
        if r.index ~= s.index or r.resourceType ~= s.resourceType or r.id ~= s.id
            or r.cardId ~= s.cardId or r.cardUpgradeCount ~= s.cardUpgradeCount
            or r.itemId ~= s.itemId or r.drinkId ~= s.drinkId or r.quantity ~= s.quantity then
            return false
        end
    end
    return true
end

local function card_menu(rw)
    if not rw or not rw.active or rw.rewardType ~= "ProduceCard" or #(rw.rewards or {}) == 0 then
        return false
    end
    for _, r in ipairs(rw.rewards) do
        if r.resourceType ~= "ProduceCard" then return false end
    end
    return true
end

-- SchedulePresent reuses a checked, hidden skip toggle on mandatory card offers.
-- Keep the original snapshot intact for replay and respect a real Skip status.
local function skip_checked(rw)
    if rw.skipVisible == false and rw.skipReady == false and
        (rw.selectStatus == "None" or rw.selectStatus == "Selected") and card_menu(rw) then
        return false
    end
    return rw.skipChecked
end

local function fresh(rw)
    if rw.selectStatus ~= "None" or (rw.selectedIndex or 0) ~= 0 or skip_checked(rw) then return false end
    for _, r in ipairs(rw.rewards) do
        if r.selected then return false end
    end
    return true
end

local function selected(rw, index)
    return rw.selectStatus == "Selected" and rw.selectedIndex == index and not skip_checked(rw)
end

-- A temporarily invisible view is NOT proof that the request completed. Only
-- suppress the same submitted selection, never a fresh unselected roll of the
-- same cards. `cfg` is resolved per run; this guard also runs without logging.
local function awaiting_dismissal(cfg, rw, ps)
    local last = cfg._submittedReward
    if not last then return false end
    if last.step == (ps and ps.stepNumber) and same_offer(last.offer, rw) then
        if last.index == 0 then
            if skip_checked(rw) or rw.selectStatus == "Skip" then return true end
        elseif last.index == rw.selectedIndex and rw.selectStatus == "Selected" then
            return true
        end
    end
    cfg._submittedReward = nil
    return false
end

local function before_final(ps)
    if ps.stepType == "AuditionFinal" or ps.status == "Finished" then return false end
    local days = ps.deckContext and ps.deckContext.remaining
    assert(type(days) == "table" and ps.stepNumber, "Mean requires the remaining produce schedule")
    for day, options in pairs(days) do
        if tonumber(day) > ps.stepNumber then
            for _, option in ipairs(options) do
                if option == "AuditionFinal|exam" then return true end
            end
        end
    end
    return false
end

local function supported_deck_scenario(ps)
    return type(ps) == "table" and type(ps.produceId) == "string"
        and ps.produceId:match("^produce%-00[1-8]$") ~= nil
end

local function has_deck_forecast(ps)
    if not supported_deck_scenario(ps) then return false end
    local dc = ps.deckContext
    if type(dc) ~= "table" or type(dc.cards) ~= "table" or #dc.cards == 0 then return false end
    local fc = dc.forecast
    if type(fc) ~= "table" or (fc.error and fc.error ~= "") then return false end
    if type(dc.remaining) ~= "table" or not ps.stepNumber then return false end
    return before_final(ps)
end

local function same_step(ps, live)
    return live and live.inProgress ~= false and live.status ~= "Finished" and (not live.error or live.error == "")
        and live.stepNumber == ps.stepNumber and live.stepType == ps.stepType and live.stepId == ps.stepId
        and live.produceId == ps.produceId and live.idolCardId == ps.idolCardId
end

local function mean_card(choice, rewards)
    local index = choice.index
    assert(type(index) == "number" and index > 0 and math.tointeger(index), "Invalid Mean reward index")
    local card
    for _, r in ipairs(rewards) do
        if r.index == index then
            assert(not card, "Duplicate reward index")
            card = r
        end
    end
    local id = card and (card.cardId ~= "" and card.cardId or card.id)
    assert(id and id ~= "" and id == choice.cardId and (card.cardUpgradeCount or 0) == choice.upgradeCount,
        "Mean recommendation does not match the offered card")
    return card
end

function M.read_decision_state(cfg, rw)
    -- No rw means a shop: keep even the opportunities where we pass or buy a drink.
    if (cfg.recordDeckDecisions and (not rw or offer_kind(rw)))
        or (cfg.useDeckSolver and card_menu(rw) and fresh(rw)) then
        return pilot.read.produce_state({ includeDeckContext = true, includeDeckForecast = true })
    end
    return pilot.read.produce_state()
end

-- Lua 5.4 closes this once per handler invocation, including early returns.
-- The offer/state are the original pre-action tables, never a post-click read.
local capture_mt = {
    __close = function(row, err)
        if err ~= nil then row.interrupted = true end
        local ok, reason = pcall(pilot.record_deck_decision, row)
        if not ok then pilot.warn("[produce.deck] recording failed: " .. tostring(reason)) end
    end,
}

local function capture(source, offer, ps, trace, existing)
    local id = existing or (trace and trace:decision_id())
    if trace then
        trace:event({kind = "offer", source = source, state = ps, offer = offer, decisionId = id})
    end
    return setmetatable({
        version = 2, source = source, state = ps, offer = offer,
        contextMissing = type(ps and ps.deckContext) ~= "table",
        indexBase = source == "shop" and 0 or 1,
        decisionId = id, decision = {decisionId = id}, scores = {},
    }, capture_mt)
end

function M.handle_reward(rw, cfg, ps, trace)
    cfg = cfg or {}
    if rw.active == false then return false, "inactive reward" end
    local rewards = rw.rewards or {}
    if #rewards == 0 then
        return false, "empty reward list"
    end

    if awaiting_dismissal(cfg, rw, ps) then
        pilot.sleep(300)
        return false, "previously submitted reward still selected"
    end

    local cards = cfg.useDeckSolver and card_menu(rw)
    if cards then
        assert(ps and ps.produceId and ps.produceId ~= "", "Missing produce state for skill-card reward")
        cards = supported_deck_scenario(ps)
    end
    -- A selected slot may be a receipt, even if automation just resumed.
    -- Only finish a selection we staged ourselves and have not submitted.
    local pending = cfg._pendingCard
    if pending and (not cards or not same_step(pending.state, ps) or not same_offer(pending.offer, rw)) then
        cfg._pendingCard = nil
        pending = nil
    end
    local checked = skip_checked(rw)
    local skipStaged = pending and pending.mean and pending.mean.action == "skip"
    if cards and not checked then
        if pending then
            if skipStaged then
                if rw.selectStatus ~= "Skip" then
                    return false, "waiting for staged skill-card skip"
                end
            elseif not selected(rw, pending.mean.index) then
                return false, "waiting for staged skill card"
            end
        elseif not fresh(rw) then
            return false, "skill-card offer is not fresh"
        end
    end

    local source = offer_kind(rw)
    if trace then trace:observe(ps, "before_reward") end
    local row <close> = cfg.recordDeckDecisions and source and capture(source, rw, ps, trace, pending and pending.decisionId)
    if trace and not source then
        trace:event({kind = "reward_offer", state = ps, offer = rw, decisionId = trace:decision_id()})
    end
    local function submit(action, index)
        if row then
            local decision = row.decision
            decision.action = action
            if action == "receive" then decision.action = index == 0 and "skip" or "take" end
            decision.index = index
            decision.request = action
            decision.message = nil
        end
        local result = pilot.act.produce_reward_action({ action = action, index = index })
        local msg = result and result.message or ""
        if row then row.decision.message = msg end
        return msg
    end

    local function receive(index)
        local msg = submit("receive", index)
        local requested = msg:find("^reward receive requested") ~= nil
        if requested then
            cfg._pendingCard = nil
            cfg._submittedReward = { step = ps and ps.stepNumber, offer = rw, index = index }
        end
        if row then row.decision.requested = requested end
        pilot.sleep(500)
        pcall(function() pilot.wait.loading_done(10000) end)
        for _ = 1, 10 do
            local chk = pilot.read.produce_reward()
            if not chk or not chk.active or not same_offer(rw, chk) then break end
            pilot.sleep(300)
        end
        if requested and trace and row and index ~= 0 then
            trace:checkpoint(source, row.decision)
        end
        return requested, msg
    end

    local bestIdx = 1
    local bestScore = -1e9
    local bestName = ""
    for _, r in ipairs(rewards) do
        local sc = score_reward(r, cfg, rw.drinkLimitWarning, ps)
        if row then row.scores[#row.scores + 1] = { index = r.index or 1, score = sc } end
        if sc > bestScore then
            bestScore = sc
            bestIdx = r.index or 1
            bestName = r.name or r.cardId or r.drinkId or "?"
        end
    end
    if row then
        row.mean = pending and pending.mean
        row.bestIndex = pending and pending.mean.index or bestIdx
    end

    -- If Skip is already checked and ready to confirm, submit it directly (index=0 so we don't re-select a slot)
    if checked and rw.receiveEnabled and rw.receiveReady ~= false then
        pilot.log("[produce.reward] confirming already-checked skip")
        local requested, msg = receive(0)
        return requested, requested and "confirmed skipped reward" or msg
    end

    if cards and checked then return false, "checked skip not ready" end

    local solverEligible = not pending and cards and before_final(ps)
    -- Only use the legacy rarity reroll gate when the deck solver is not active
    -- for this reward (e.g. solver disabled, unsupported scenario, or post-final).
    local isCardReward = tostring(rw.rewardType or ""):find("Card") ~= nil
    if not pending and not solverEligible and isCardReward and bestScore < 11 and rw.rerollEnabled then
        pilot.log(string.format("[produce.reward] best score %.1f too low -> reroll", bestScore))
        submit("reroll", bestIdx)
        pilot.sleep(700)
        return true, "rerolled reward"
    end

    local function confirm_staged_skip(initial)
        local function check_skip(cur)
            if not cur or not cur.active then return "gone" end
            if not same_offer(rw, cur) or not same_step(ps, pilot.read.produce_state()) then
                return "changed"
            end
            if (skip_checked(cur) or cur.selectStatus == "Skip")
                and cur.receiveEnabled and cur.receiveReady ~= false then
                return cur
            end
        end
        local ready = initial and check_skip(initial)
        if not ready then
            if pilot.time and pilot.time.monotonic_ms and pilot.wait and pilot.wait.change then
                local ui = require("lib.ui")
                ready = ui.wait_until(function()
                    return check_skip(pilot.read.produce_reward())
                end, 2000, "跳过按钮就绪")
            else
                ready = check_skip(pilot.read.produce_reward())
            end
        end
        if type(ready) == "table" then
            local requested, msg = receive(0)
            return requested, requested and "skipped reward (solver)" or msg
        elseif ready == "changed" then
            cfg._pendingCard = nil
            return false, "offer changed during skip"
        end
        return false, "skip not ready"
    end

    local after
    if pending then
        if skipStaged then
            return confirm_staged_skip(rw)
        end
        bestIdx, bestName = pending.mean.index, pending.mean.cardId
        after = rw
    elseif solverEligible then
        local mean = pilot.solver.choose_card({ state = ps, offer = rw })
        if row then row.mean = mean end
        local action = mean.action or "take"
        if action ~= "take" and action ~= "skip" and action ~= "reroll" then
            error("Invalid Mean reward action: " .. tostring(action))
        end
        local card
        if action == "take" then
            card = mean_card(mean, rewards)
            bestIdx = mean.index
            bestName = card.name and card.name ~= "" and card.name or mean.cardId
            if row then row.bestIndex = bestIdx end
            pilot.log(string.format("[produce.reward] Mean recommends #%d %s +%d (samples=%d, %.0fms)",
                bestIdx, bestName, mean.upgradeCount, mean.samples, mean.elapsedMs))
        elseif action == "skip" then
            if not rw.skipVisible or rw.skipReady == false then
                error("Mean recommended skip when skip is unavailable")
            end
            bestIdx = 0
            bestName = "SKIP"
            if row then row.bestIndex = 0 end
            pilot.log(string.format("[produce.reward] Mean recommends SKIP (samples=%d, %.0fms)",
                mean.samples or 0, mean.elapsedMs or 0))
        elseif action == "reroll" then
            if not rw.rerollEnabled then
                error("Mean recommended reroll when reroll is disabled")
            end
            bestIdx = (type(mean.index) == "number" and mean.index > 0) and mean.index or bestIdx
            if row then row.bestIndex = bestIdx end
            local adv = mean.reroll and mean.reroll.advantage or 0
            local se = mean.reroll and mean.reroll.pairedSe or 0
            local reqAdv = mean.reroll and mean.reroll.requiredAdvantage
            local scarcity = mean.reroll and mean.reroll.scarcity
            if type(reqAdv) == "number" and type(scarcity) == "number" then
                pilot.log(string.format("[produce.reward] Mean recommends REROLL (adv=%+.1f, req=%.1f, se=%.1f, scarcity=%.2f, samples=%d, %.0fms)",
                    adv, reqAdv, se, scarcity, mean.samples or 0, mean.elapsedMs or 0))
            else
                pilot.log(string.format("[produce.reward] Mean recommends REROLL (adv=%+.1f, se=%.1f, samples=%d, %.0fms)",
                    adv, se, mean.samples or 0, mean.elapsedMs or 0))
            end
        end
        -- The solver yields. Never apply a slot, skip, or reroll to a different
        -- roll, a receipt, a user selection, or the next step of the same run.
        local live = pilot.read.produce_state()
        local offer = pilot.read.produce_reward()
        if not same_step(ps, live) or not offer or not offer.active or not same_offer(rw, offer)
            or not fresh(offer) or offer.rerollText ~= rw.rerollText or offer.rerollEnabled ~= rw.rerollEnabled
            or offer.skipVisible ~= rw.skipVisible then
            return false, "skill-card offer changed during Mean solve"
        end
        if action == "reroll" then
            submit("reroll", bestIdx)
            pilot.sleep(700)
            return true, "rerolled reward (solver EV)"
        end
        cfg._pendingCard = { state = ps, offer = rw, mean = mean, decisionId = row and row.decisionId }
        if action == "skip" then
            submit("skip", 0)
            return confirm_staged_skip(nil)
        end
    else
        pilot.log(string.format("[produce.reward] selecting #%d %s (score=%.1f)", bestIdx, bestName, bestScore))
    end

    if not pending then
        submit("select", bestIdx)
        pilot.sleep(250)
        after = pilot.read.produce_reward()
    end
    if after and after.active then
        if after.receiveEnabled and after.receiveReady == false then
            for _ = 1, 6 do
                pilot.sleep(250)
                after = pilot.read.produce_reward()
                if not after or not after.active or after.receiveReady ~= false or not after.receiveEnabled then
                    break
                end
            end
        end
        if after and after.active then
            local staged = cfg._pendingCard
            if (staged or after.rewards) and not same_offer(rw, after) then
                return false, "offer changed during selection"
            end
            if staged and (not same_step(ps, pilot.read.produce_state())
                or not (selected(after, bestIdx) or (after.receiveEnabled == false and fresh(after)))) then
                return false, "skill-card selection changed"
            end
            if after.receiveEnabled and after.receiveReady ~= false then
                if row then
                    for _, r in ipairs(rewards) do
                        if r.index == bestIdx then
                            row.decision.resourceType = r.resourceType or rw.rewardType
                            row.decision.resourceId = staged and staged.mean.cardId or r.id or r.cardId or r.itemId
                            row.decision.upgradeCount = r.cardUpgradeCount
                            row.decision.stepNumber = ps and ps.stepNumber
                            break
                        end
                    end
                end
                local requested, msg = receive(bestIdx)
                return requested, requested and ("requested reward #" .. tostring(bestIdx) .. " " .. bestName) or msg
            elseif after.receiveEnabled == false and after.skipVisible and after.skipReady ~= false then
                pilot.log("[produce.reward] receive disabled -> toggling skip & confirming (index=0)")
                submit("skip", 0)
                pilot.sleep(250)
                local afterSkip = pilot.read.produce_reward()
                if afterSkip and afterSkip.active and afterSkip.receiveEnabled and afterSkip.receiveReady ~= false
                    and (not (staged or afterSkip.rewards) or same_offer(rw, afterSkip))
                    and (not staged or ((skip_checked(afterSkip) or afterSkip.selectStatus == "Skip")
                        and same_step(ps, pilot.read.produce_state()))) then
                    local requested, msg = receive(0)
                    return requested, requested and "skipped unreceivable reward" or msg
                end
                return false, "skip not ready"
            else
                return false, "reward button not ready"
            end
        end
    end
    return true, "reward selected"
end

local function selector_indices(sel, upgrade, cfg)
    local count = math.max(1, tonumber(sel.min) or 1)
    local indices = {}
    if not upgrade then
        for i, c in ipairs(sel.cards) do
            if not c.restricted then indices[#indices + 1] = i - 1 end
            if #indices == count then return indices end
        end
        return nil
    end

    -- The overlay sorts the deck independently and includes greyed-out
    -- cards. Inventory supplies rarity, never the index or CanCustomize.
    local inventory = pilot.read.produce_cards()
    local rarity = {}
    for _, c in ipairs(inventory and inventory.cards or {}) do
        if not c.deleted and c.upgradeCount == 0 and c.category ~= "Trouble" and c.produceCardId then
            rarity[c.produceCardId] = c.rarity
        end
    end
    local candidates = {}
    for i, c in ipairs(sel.cards) do
        if not c.restricted and c.upgradeCount == 0 and rarity[c.id] then
            candidates[#candidates + 1] = {
                index = i - 1, selected = c.selected == true,
                score = score_reward({ cardRarity = rarity[c.id] }, cfg),
            }
        end
    end
    if #candidates < count then return nil end
    table.sort(candidates, function(a, b)
        if a.selected ~= b.selected then return a.selected end
        if a.score ~= b.score then return a.score > b.score end
        return a.index < b.index
    end)
    for i = 1, count do indices[i] = candidates[i].index end
    return indices
end

local function selector_foreground(layer)
    local st = pilot.state()
    return st.layersActive and st.topLayer == layer and not st.loading and not st.errorSheetActive
end

local function read_preview(layer, sel, indices)
    if not selector_foreground(layer) then return nil end
    local ex = pilot.read.exam_state()
    local grid = ex and not ex.active and ex.selectOverlay
    if not grid or not grid.active or grid.selectorId ~= sel.selectorId or grid.min ~= sel.min
        or grid.max ~= sel.max or not grid.cards then return nil end
    for _, i in ipairs(indices) do
        local old, now = sel.cards[i + 1], grid.cards[i + 1]
        if not now or now.restricted or old.id ~= now.id or old.upgradeCount ~= now.upgradeCount then
            return nil
        end
    end
    return grid
end

local function confirm_preview(layer, sel, indices, change)
    -- The first tap can be only a preview. Wait for the client to select
    -- the requested rows and enable the execute button before submitting.
    local ui = require("lib.ui")
    return ui.wait_until(function()
        local grid = read_preview(layer, sel, indices)
        if not grid then return "NO_CARD_SELECTOR_ACTIVE" end
        if grid[change and "changeReady" or "upgradeReady"] then
            for _, i in ipairs(indices) do
                if grid.cards[i + 1].selected ~= true then
                    return "card select NOT confirmed: different card selected"
                end
            end
            local res = pilot.act.exam_select_cards({
                indices = indices, selectorId = sel.selectorId, confirmSelection = true,
            })
            return tostring(res and res.message or "")
        end
    end, 4000, "技能卡预览") or "card select NOT confirmed: waiting for preview"
end

local function selector_mutation_kind(layer, sel)
    if layer == "ProduceUpgradeCardSelectorOverlayPresenter" then return "upgrade" end
    if layer == "ProduceChangeCardSelectorOverlayPresenter" then return "change" end
    local desc = tostring(sel and sel.description or "")
    if desc:find("強化", 1, true) then return "upgrade" end
    if desc:find("チェンジ", 1, true) or desc:find("交換", 1, true) then return "change" end
    return "delete"
end

local function validate_solver_selector_indices(sel, indices, upgrade)
    local count = math.max(1, tonumber(sel.min) or 1)
    if type(indices) ~= "table" or #indices ~= count then return nil end
    local seen = {}
    local out = {}
    for _, idx in ipairs(indices) do
        if type(idx) ~= "number" or not math.tointeger(idx) or idx < 0 or idx >= #sel.cards or seen[idx] then
            return nil
        end
        local card = sel.cards[idx + 1]
        if not card or card.restricted then return nil end
        if upgrade and (card.upgradeCount or 0) > 0 then return nil end
        seen[idx] = true
        out[#out + 1] = idx
    end
    return out
end

local function solve_selector_indices(layer, sel, upgrade, cfg, ps)
    if not (cfg and cfg.useDeckSolver and pilot.solver and pilot.solver.choose_deck_mutation) then
        return nil, nil
    end
    if ps == nil and pilot.read and pilot.read.produce_state then
        local okRead, live = pcall(pilot.read.produce_state, { includeDeckContext = true, includeDeckForecast = true })
        if okRead then ps = live end
    end
    if not has_deck_forecast(ps) then return nil, nil end
    local kind = selector_mutation_kind(layer, sel)
    local ok, res = pcall(pilot.solver.choose_deck_mutation, { kind = kind, state = ps, overlay = sel })
    if not ok or type(res) ~= "table" then
        pilot.warn(string.format("[produce.selector] solver fallback (%s): %s", kind, tostring(res)))
        return nil, nil
    end
    local valid = validate_solver_selector_indices(sel, res.indices, upgrade)
    if not valid then
        pilot.warn(string.format("[produce.selector] solver returned invalid %s indices -> fallback", kind))
        return nil, nil
    end
    pilot.log(string.format("[produce.selector] solver %s -> [%s] %s (samples=%d, %.0fms)",
        kind, table.concat(valid, ","), tostring(res.cardId or ""), res.samples or 0, res.elapsedMs or 0))
    return valid, res
end

function M.handle_card_selector(layer, sel, cfg, trace, ps)
    if not sel or not sel.active or not sel.cards or #sel.cards == 0 then
        return false, "card selector not ready"
    end
    local upgrade = layer == "ProduceUpgradeCardSelectorOverlayPresenter"
    local change = layer == "ProduceChangeCardSelectorOverlayPresenter"
    if change and (type(sel.changeReady) ~= "boolean" or not sel.selectorId or sel.selectorId == 0) then
        return false, "换卡预览不可用，请更新游戏桥"
    end
    local indices, solved = solve_selector_indices(layer, sel, upgrade, cfg, ps)
    if not indices then
        indices = selector_indices(sel, upgrade, cfg)
    end
    if not indices then return false, "not enough selectable cards" end
    trace:checkpoint("before_selector")
    if not selector_foreground(layer) then return false, "foreground changed before selection" end
    if upgrade or change then
        if not read_preview(layer, sel, indices) then return false, "card preview changed" end
    end
    local msg = ""
    for attempt = 1, 4 do
        local res = pilot.act.exam_select_cards({ indices = indices, selectorId = sel.selectorId })
        msg = tostring(res and res.message or "")
        if not (msg:find("^card select NOT confirmed: scrolling to card ") or msg:find("^card select scrolling:")) then
            break
        end
        if attempt == 4 then break end
        pilot.sleep(300)
        if not selector_foreground(layer) then return false, "foreground changed while scrolling selector" end
        if upgrade or change then
            if not read_preview(layer, sel, indices) then return false, "card preview changed while scrolling" end
        end
    end
    if (upgrade or change) and msg:find("^card select staged:") then
        msg = confirm_preview(layer, sel, indices, change)
    end
    pilot.log(string.format("[produce] %s [%s] -> %s", layer, table.concat(indices, ","), msg))
    if msg:find("^card select NOT confirmed") or msg:find("^card select failed:")
        or msg == "NO_CARD_SELECTOR_ACTIVE" then
        return false, msg
    end
    -- An uncertain reply is not permission to repeat a possibly committed action.
    pilot.sleep(700)
    pcall(function() pilot.wait.loading_done(10000) end)
    trace:checkpoint("card_selector", { layer = layer, indices = indices, overlay = sel, solver = solved, message = msg })
    return true
end

-- A support effect can also open an upgrade receipt above an exam reward.
-- OverlayButton can stay active but non-interactive while ScreenButton owns input.
local differenceButton = "ProduceCardDifferenceView(Clone)/ScreenButton"
local differenceText = "ProduceCardDifferenceView(Clone)/UIContentArea/Message Container/Animation Root/Message Text"
local dialogButton = "ProduceDialogOverlay/FullScreen/OverlayButton"
local examRoot = "ScreenCanvas/ContentArea/"
local rewardRoot = examRoot .. "RewardPanel/"

local function active_path(name, path)
    if not (pilot.read and pilot.read.find) then return nil end
    local res = pilot.read.find({ pattern = name })
    for _, node in ipairs(res and res.matches or {}) do
        if node.active and (node.path == path
            or (node.path and node.path:sub(-#path - 1) == "/" .. path)) then
            return node
        end
    end
end

local function difference_layer(st)
    if not st or st.loading or st.errorSheetActive then return nil end
    local top = st.topLayer
    if not st.layersActive and (not top or top == "" or top == "(none)") then
        return "(none)"
    end
    if st.layersActive and top == "ProduceCustomizeCardSelectorOverlayPresenter" then
        return top
    end
    return nil
end

local function difference_foreground(st, screen)
    return st.screen == screen and (screen == "ScheduleEvent" or screen == "RemainActivateEffect"
        or screen == "ScheduleCustomize" or screen == "ScheduleShop" or screen == "ScheduleInterval"
        or screen == "ScheduleOpenLesson" or screen == "ScheduleLesson" or screen == "ScheduleSelfLesson"
        or screen == "SchedulePresent" or screen == "ScheduleBusiness" or screen == "ExamResult")
        and difference_layer(st) ~= nil
end

local function dismiss_difference(path, pointer, expectedLayer)
    local action = pointer and pilot.act.click_path or pilot.act.invoke_callback
    local out = action({ path = path, expectedLayer = expectedLayer or "(none)" })
    local reply = tostring(out and out.message or "")
    pilot.log("[produce] card result " .. path .. " -> " .. reply)
    return reply
end

function M.handle_card_change(st)
    local screen = st.screen
    if not difference_foreground(st, screen) then return false end
    -- A support-triggered upgrade is a sibling of RewardPanel. Bind both
    -- controls to the same full path, never to the short prefab alias alone.
    local root = screen == "ExamResult" and rewardRoot or ""
    if screen == "ExamResult" and active_path("ScreenButton", examRoot .. differenceButton) then
        root = examRoot
    end
    local button = root .. differenceButton
    if not active_path("ScreenButton", button) then return false end

    local sentScreen, sentDialog = false, false
    local disabledDialog, pointer = false, nil
    local reply = "等待换卡或强化结果"
    for tick = 1, 14 do
        pilot.sleep(300)
        if not difference_foreground(pilot.state(), screen) then return true end
        if not active_path("ScreenButton", button) then return true end
        -- A successful dispatch is not proof of dismissal. Wait through
        -- animation, without repeating a click that may already have landed.
        if sentDialog or tick == 14 then goto wait end
        local overlay = not disabledDialog and active_path("OverlayButton", dialogButton)
        if overlay or screen == "ExamResult" then
            -- Shared with rewards and settlement; never act on the mask alone.
            local label = active_path("Message Text", root .. differenceText)
            if not label or not label.text or label.text == "" then goto wait end
            if root == examRoot and not label.text:match(".+を強化しました$") then goto wait end
        end
        local path = overlay and dialogButton or button
        if not overlay and sentScreen then goto wait end
        local live = pilot.state()
        local expectedLayer = difference_layer(live)
        if not difference_foreground(live, screen) or not expectedLayer then return true end
        reply = dismiss_difference(path, pointer == path or (not overlay and not disabledDialog), expectedLayer)
        if reply:find("^blocked:") then
            -- Unity still lists a disabled overlay in FindMatches. The
            -- underlying result has a separate, independently guarded button.
            if overlay and reply:find("CanvasGroup(OverlayButton)", 1, true) then
                disabledDialog = true
            elseif not overlay and reply:find("DialogBackBlocking", 1, true) then
                disabledDialog = false
            end
        elseif reply:find("^no wired callback") then
            pointer = path
        elseif overlay then
            sentDialog = true
        else
            sentScreen = true
        end
        ::wait::
    end
    return true, "换卡或强化结果页未关闭，请点按结果页后继续（" .. reply .. "）"
end

-- This notice puts its only OK on Cancel, not Execute. Do not treat it as
-- an unread story confirmation or apply this rule to other simple sheets.
function M.close_support_notice()
    local ui = require("lib.ui")
    local layer = "SimpleSheetPresenter"
    local root = "Canvas/UIContentArea/SheetMoveRoot/SheetRoot/"
    local nodes = {}
    for _, n in ipairs(pilot.read.layout().nodes) do
        if n.active and n.path:sub(1, #root) == root then
            local key = n.path:sub(#root + 1)
            if nodes[key] then return false, "支援事件弹窗重叠" end
            nodes[key] = n
        end
    end
    local function text(key) return nodes[key] and nodes[key].text end
    local cancel = nodes["Buttons/CancelButton"]
    if text("Title") ~= "サポートイベント効果" then return nil end
    if text("ContentRoot/Description") ~= "効果による影響がないため、イベント効果は発揮されませんでした。"
        or nodes["Buttons/ExecuteButton"] or not cancel or not cancel.clickable or not cancel.interactable
        or text("Buttons/CancelButton/ButtonRoot/Main/Text") ~= "OK" then
        return false, "未识别的支援事件提示"
    end
    local st = pilot.state()
    if st.screen ~= "ScheduleEvent" or st.topLayer ~= layer or not st.layersActive or not st.sheetReady
        or st.loading or st.errorSheetActive then return false, "支援事件提示已变化" end
    local r = pilot.act.sheet_close({expectedLayer=layer})
    if not ui.requested(r) then return false, r.message or r.status end
    if not ui.wait_until(function() return pilot.state().topLayer ~= layer end, 5000) then
        return false, "未确认支援事件提示关闭"
    end
    return true
end

function M.has_ready_event_choice(ev)
    if not ev or not ev.active or not ev.choices then return false end
    if ev.isEventExecuting == true or ev.isEventExecuted == true or ev.isBusy == true then
        return false
    end
    if ev.choicesReady == false then
        return false
    end
    for _, c in ipairs(ev.choices) do
        if (c.index or 0) >= 1 and c.active ~= false and c.valid ~= false and c.disabled ~= true and c.ready ~= false then
            return true
        end
    end
    return false
end

-- Hard lessons are schedule steps presented as story choices. Their choice
-- payloads have no stat gains, so treating them as events always favors #1.
local hardLessons = {
    LessonVocalHard = {axis="vocal", label="ボーカルを重点的に"},
    LessonDanceHard = {axis="dance", label="ダンスを重点的に"},
    LessonVisualHard = {axis="visual", label="ビジュアルを重点的に"},
}

function M.is_hard_lesson(ps, ev)
    for _, option in ipairs(ps.currentOptions or {}) do
        if hardLessons[option:match("^[^|]+")] then return true end
    end
    -- An incomplete schedule must not route these labels to the generic scorer.
    for _, choice in ipairs(ev.choices or {}) do
        for _, spec in pairs(hardLessons) do
            if choice.active and choice.text == spec.label then return true end
        end
    end
    return false
end

local function hard_lesson_index(ev, label)
    local index
    for _, choice in ipairs(ev.choices or {}) do
        if choice.active and choice.text == label then
            if index or not choice.valid or choice.disabled or not choice.ready then return end
            index = choice.index
        end
    end
    return index
end

function M.handle_hard_lesson(ev, ps, cfg)
    local opts = pilot.read.produce_options()
    if not ps.inProgress or ps.status ~= "SelectNextStep" or not ps.pendingStepNumber
        or opts.currentStepNumber ~= ps.stepNumber or not ps.stepId or ps.stepId == "" or ev.stepId ~= ps.stepId
        or opts.pendingStepNumber ~= ps.pendingStepNumber then return false, "追赶课程日程已变化" end
    local cells = {}
    for _, cell in ipairs(opts.cells or {}) do
        local spec = hardLessons[cell.stepType]
        if spec and cell.selectable then
            local value, limit = ps[spec.axis], ps[spec.axis .. "Limit"]
            if value and limit and value < limit then cells[#cells+1] = cell end
        end
    end
    if #cells == 0 then return false, "没有确认可提升属性的追赶课程" end
    local step, reason, planning = planner.choose_step(ps, {
        pendingStepNumber=opts.pendingStepNumber, cells=cells, refreshAvailable=false,
    }, pilot.read.produce_schedule(), cfg)
    local spec = hardLessons[step]
    local index = spec and hard_lesson_index(ev, spec.label)
    if not index then return false, "追赶课程选项未就绪：" .. tostring(step) end
    local current = pilot.read.produce_state()
    local live = pilot.read.produce_event()
    local st = pilot.state()
    if not current.inProgress or current.produceId ~= ps.produceId or current.idolCardId ~= ps.idolCardId
        or current.pendingStepNumber ~= ps.pendingStepNumber or current.stepId ~= ps.stepId
        or current[spec.axis] ~= ps[spec.axis] or current[spec.axis .. "Limit"] ~= ps[spec.axis .. "Limit"]
        or st.screen ~= "ScheduleStoryPlayer" or st.layersActive or st.loading or st.errorSheetActive
        or st.topLayer ~= "(none)" or not M.has_ready_event_choice(live) or live.stepId ~= ev.stepId
        or live.eventId ~= ev.eventId or hard_lesson_index(live, spec.label) ~= index then
        return false, "追赶课程选择页已变化"
    end
    pilot.log("[produce] " .. reason)
    local res = pilot.act.produce_event_choose({index=index, planning=planning})
    local msg = tostring(res and res.message or "")
    return msg:find("execution requested", 1, true) ~= nil, msg, index, planning
end

function M.handle_event(ev, ps, cfg)
    local choices = ev.choices or {}
    local cells, labels, hasAttributes = {}, {}, false
    local stamina = (ps and ps.stamina) or 20
    local maxStamina = math.max(1, (ps and ps.maxStamina) or 30)
    local ratio = stamina / maxStamina

    local bestIdx = nil
    local bestScore = -1e9
    local bestLabel = ""

    local pp = (ps and ps.producePoint) or 0
    for _, c in ipairs(choices) do
        if (c.index or 0) >= 1 and c.active ~= false and c.valid ~= false and c.disabled ~= true and c.ready ~= false then
            local score = 0
            local badge = tostring(c.badge or "")
            local text = tostring(c.text or "")
            local desc = tostring(c.description or "")

            -- In ProduceStepEventSuggestion, `stamina` and `producePoint` are positive COSTS;
            -- stamina/PP/stat GAINS come from ProduceEffects (`staminaRecoverFlat/Permil`, `producePointGain`, `statGain`).
            local stCost = (c.staminaCost ~= nil) and c.staminaCost or math.abs(c.stamina or 0)
            local stRecFlat = c.staminaRecoverFlat or 0
            local stRecPermil = c.staminaRecoverPermil or 0
            local stGain = stRecFlat + math.floor(maxStamina * (stRecPermil / 1000) + 0.5)
            local netStamina = stGain - stCost

            local ppCost = (c.producePointCost ~= nil) and c.producePointCost or math.abs(c.producePoint or 0)
            local ppGain = c.producePointGain or 0
            local netPP = ppGain - ppCost
            local statGain = c.statGain or 0

            -- Strongly avoid trouble cards or risky low-probability choices.
            -- Never penalize Card-Change descriptions like "トラブルカード以外のスキルカード...".
            if badge:find("トラブル", 1, true) or mentions_trouble_penalty(desc) then score = score - 60 end
            if c.alwaysSuccessful == false and (c.successProbabilityPermyriad or 10000) < 7000 then
                score = score - 25
            end

            -- Stamina valuation: value real effective heal (clamped to missing HP) and penalize draining below safe floor
            if netStamina > 0 then
                local effectiveHeal = math.min(maxStamina - stamina, netStamina)
                score = score + effectiveHeal * (ratio < 0.55 and 3.8 or 1.4)
            elseif netStamina < 0 then
                local afterHp = stamina + netStamina
                if afterHp <= 2 then
                    score = score - 80
                elseif afterHp < 5 then
                    score = score - 35
                else
                    score = score + netStamina * (ratio < 0.45 and 2.5 or 0.7)
                end
            end

            -- Do not add the scalar statGain on top of the per-axis projection.
            local byAxis = c.vocal ~= nil or c.dance ~= nil or c.visual ~= nil
            if not byAxis then score = score + statGain * 0.75 end
            if c.hasReward then
                score = score + 14
            end
            if netPP > 0 then
                score = score + netPP * 0.25
            elseif netPP < 0 then
                if pp + netPP < 0 then
                    score = score - 100
                else
                    score = score + netPP * 0.15
                end
            end
            if c.produceCardId and c.produceCardId ~= "" then
                score = score + 18 + (c.produceCardUpgradeCount or 0) * 10
            end
            if netStamina == 0 and stCost == 0 and (
                text:find("体力回復", 1, true)
                or text:find("体力を回復", 1, true)
                or text:find("体力%+")
                or desc:find("体力回復", 1, true)
                or desc:find("体力を回復", 1, true)
            ) then
                score = score + (ratio < 0.6 and 20 or 5)
            end

            local label = text ~= "" and text or ("#" .. tostring(c.index))
            if byAxis and ((c.vocal or 0) ~= 0 or (c.dance or 0) ~= 0 or (c.visual or 0) ~= 0
                or (c.starGain or 0) ~= 0 or (c.voteCountGain or 0) ~= 0) then
                hasAttributes = true
            end
            labels[c.index] = label
            cells[#cells + 1] = {
                stepType = "EventChoice", kind = "event", selectable = true, choiceIndex = c.index,
                reward = {
                    vocal = c.vocal, dance = c.dance, visual = c.visual, includesGrowth = true,
                    voteCountGain = c.voteCountGain, starGain = c.starGain, bonuses = c.bonuses,
                    staminaCost = stCost, staminaRecoverFlat = stGain,
                    producePointCost = ppCost, producePointGain = ppGain, choiceValue = score,
                },
            }
            if score > bestScore then
                bestScore, bestIdx, bestLabel = score, c.index, label
            end
        end
    end

    local planning
    if hasAttributes and #cells > 1 and ps then
        -- The current step has already been selected. Start with its live choices,
        -- not the pending (next) week's schedule reward.
        local schedule = pilot.read.produce_schedule() or {}
        local result = planner.plan_dp(ps, {
            pendingStepNumber = ps.stepNumber, cells = cells,
        }, schedule, cfg)
        if result.choiceIndex then
            bestIdx, bestScore = result.choiceIndex, result.value
            bestLabel = labels[bestIdx]
            planning = planner.decision_trace(ps, result)
        end
    end

    if not bestIdx then
        return false, "no selectable event choice"
    end

    pilot.log(string.format("[produce.event] choosing #%d %s (score=%.1f)", bestIdx, bestLabel, bestScore))
    local res = pilot.act.produce_event_choose({ index = bestIdx, planning = planning })
    local msg = tostring(res and res.message or "")
    pilot.log("[produce.event] -> " .. msg)
    if not msg:find("execution requested") then
        pilot.sleep(500)
        return false, msg
    end
    -- Wait for server request & animation to consume the choice so we never double-submit StepEvent (Error 1001)!
    pilot.sleep(600)
    pcall(function() pilot.wait.loading_done(10000) end)
    for _ = 1, 12 do
        local chk = pilot.read.produce_event()
        if not chk or not chk.active or chk.isEventExecuted == true or chk.choicesReady == false then
            break
        end
        pilot.sleep(300)
    end
    return true, "chose event #" .. tostring(bestIdx), bestIdx, planning
end

-- Only these replies are emitted before the buy button has been clicked.
-- A timeout, an unrecognised reply or a missing confirm is not safe to retry.
local function definitely_not_bought(msg)
    return msg:find("^SHOP_BUY_DISABLED:") or msg:find("^SHOP_ALREADY_PURCHASED:")
        or msg:find("^SHOP_ITEM_LOCKED:") or msg:find("^SHOP_SLOT_EMPTY:")
end

local function still_offered(shop, item)
    for _, live in ipairs(shop.items or {}) do
        if live.index == item.index then
            return not live.purchased and not live.locked and live.resourceType == item.resourceType
                and live.resourceId == item.resourceId and live.upgradeCount == item.upgradeCount
                and live.price == item.price
        end
    end
    return false
end

local function is_shop_selector_layer(layer)
    return layer == "ProduceUpgradeCardSelectorOverlayPresenter"
        or layer == "ProduceCardSelectorOverlayPresenter"
        or layer == "ProduceChangeCardSelectorOverlayPresenter"
end

local function is_shop_service_type(rt)
    return rt:find("Upgrade") ~= nil or rt:find("Delete") ~= nil or rt:find("Change") ~= nil
end

local function is_shop_customize_item(it)
    local rt = tostring(it and it.resourceType or "")
    return rt:find("Customize", 1, true) ~= nil or (it and it.slotCategory == "card_customize")
end

local function is_shop_stamina_item(it)
    local rt = tostring(it and it.resourceType or "")
    return rt == "Stamina" or rt:find("Stamina", 1, true) ~= nil or (it and it.slotCategory == "recover_stamina")
end

local function is_shop_confirm_layer(top)
    return type(top) == "string" and (
        top:find("ShopConfirm", 1, true) ~= nil
        or top == "ProduceStaminaRecoverSheetPresenter"
        or top:find("IntervalConfirm", 1, true) ~= nil
        or top:find("RecoverStaminaConfirm", 1, true) ~= nil
    )
end

local function find_shop_slot(shop, idx)
    for _, it in ipairs((shop and shop.items) or {}) do
        if it.index == idx then return it end
    end
    return nil
end

local function compute_stamina_buy_count(it, curStamina, curMaxStamina, staminaTarget, pp, reservePP)
    local unitPrice = tonumber(it and it.price) or 0
    local recoverVal = tonumber(it and it.staminaRecoverValue) or 0
    if recoverVal <= 0 or curStamina == nil or curMaxStamina == nil or staminaTarget == nil
        or curStamina >= staminaTarget or curStamina >= curMaxStamina then
        return 1
    end
    local step = math.max(1, recoverVal)
    local neededTicks = math.ceil((staminaTarget - curStamina) / step)
    local maxByHP = math.ceil((curMaxStamina - curStamina) / step)
    local count = math.min(neededTicks, maxByHP)
    if unitPrice > 0 then
        local maxByTotalPP = math.floor(pp / unitPrice)
        local maxByBudget = math.floor(math.max(0, pp - (reservePP or 0)) / unitPrice)
        local ppCap = math.min(maxByTotalPP, math.max(1, maxByBudget))
        count = math.min(count, ppCap)
    end
    return math.max(1, count)
end

local function shop_buy_progressed(nextShop, prevPP, buyMeta)
    if not nextShop or type(nextShop.producePoint) ~= "number" then
        return false
    end
    if buyMeta and buyMeta.kind == "disabled_replan" then
        return nextShop.producePoint == prevPP
    elseif buyMeta and buyMeta.price == 0 then
        -- Free 0-PP services (e.g. Interval #9 CardCustomize) do not reduce PP;
        -- verify strict slot progress (remainCount drop, purchased, or canBuy=false).
        local afterSlot = find_shop_slot(nextShop, buyMeta.index)
        return (nextShop.producePoint < prevPP)
            or (afterSlot == nil)
            or (afterSlot.purchased == true)
            or (afterSlot.canBuy == false)
            or (type(buyMeta.remainCount) == "number" and type(afterSlot.remainCount) == "number"
                and afterSlot.remainCount < buyMeta.remainCount)
    else
        return nextShop.producePoint < prevPP
    end
end

--- Wait up to `timeoutMs` for a confirmed shop purchase/refresh RPC to settle.
--- Uses `lib.ui.wait_until` when `pilot.time` and `pilot.wait.change` are available,
--- falling back to a bounded poll in offline unit tests without a clock/change stub.
local function wait_shop_progress(prevPP, buyMeta, timeoutMs, requireNoLayers)
    local function check()
        local st = pilot.state()
        if st.errorSheetActive then
            return { kind = "error", state = st }
        end
        if st.loading then
            return nil
        end
        local top = tostring(st.topLayer or "")
        if st.layersActive then
            if top:find("ProduceDrinkMax", 1, true) then
                return { kind = "drink_max", state = st }
            end
            if requireNoLayers or is_shop_confirm_layer(top) then
                return nil
            end
        end
        local s = pilot.read and pilot.read.produce_shop and pilot.read.produce_shop()
        if not s or not s.shopScreenOpen then
            return { kind = "closed", shop = s, state = st }
        end
        if shop_buy_progressed(s, prevPP, buyMeta) then
            return { kind = "progressed", shop = s, state = st }
        end
        return nil
    end

    if pilot.time and pilot.time.monotonic_ms and pilot.wait and pilot.wait.change then
        local ui = require("lib.ui")
        return ui.wait_until(check, timeoutMs or 4000)
    end
    local maxChecks = math.max(1, math.min(8, math.ceil((timeoutMs or 4000) / 500)))
    for i = 1, maxChecks do
        local hit = check()
        if hit then return hit end
        if i < maxChecks and pilot.sleep then pilot.sleep(250) end
    end
    return nil
end

local function is_blocked_shop_drink(it)
    if type(it) ~= "table" then return false end
    local rt = tostring(it.resourceType or "")
    local isDrink = rt:find("ProduceDrink") ~= nil
        or (rt:find("Drink", 1, true) ~= nil and rt:find("ProduceCard") == nil)
    if not isDrink then return false end
    local rarity = normalize_rarity(it.rarity)
    return rarity == "R" or rarity == "N"
end

local function clone_shop_excluding_disabled(curShop, disabledIndices, drinksBlocked)
    local copy = {}
    for k, v in pairs(curShop) do copy[k] = v end
    local items = {}
    local changed = false
    for i, it in ipairs(curShop.items or {}) do
        local rt = tostring(it.resourceType or "")
        if disabledIndices[it.index]
            or (drinksBlocked and rt:find("Drink", 1, true) ~= nil)
            or is_blocked_shop_drink(it) then
            local c = {}
            for k, v in pairs(it) do c[k] = v end
            c.canBuy = false
            items[i] = c
            changed = true
        else
            items[i] = it
        end
    end
    if not changed then
        return curShop
    end
    copy.items = items
    return copy
end

local function is_shop_item_buyable(it)
    if type(it) ~= "table" or it.purchased or it.locked or it.isExclude == true or it.canBuy == false then
        return false
    end
    -- Bridge emits remainCount = -1 for unlimited slots; only 0 means exhausted.
    if type(it.remainCount) == "number" and it.remainCount == 0 then
        return false
    end
    return true
end

local function min_shop_target_price(items)
    local best = nil
    for _, it in ipairs(items or {}) do
        local price = tonumber(it.price) or 0
        local rt = tostring(it.resourceType or "")
        if price > 0 and it.isExclude ~= true and not is_blocked_shop_drink(it)
            and (rt:find("ProduceCard") ~= nil or rt:find("Drink") ~= nil or is_shop_service_type(rt)) then
            if not best or price < best then best = price end
        end
    end
    if not best then return 60 end
    if best < 40 then return 40 end
    if best > 100 then return 100 end
    return best
end

local function should_refresh_shop(curShop, solverRes, pp, reservePP, spendDays, refreshCount, maxRefreshes)
    if not (pilot.act and type(pilot.act.produce_shop_refresh) == "function") then
        return false, "refresh_api_unavailable", 0
    end
    if refreshCount >= maxRefreshes then
        return false, "max_refreshes_reached", 0
    end
    if curShop.refreshEnabled ~= true or curShop.refreshReady == false then
        return false, "refresh_disabled", 0
    end
    local refreshPrice = tonumber(curShop.refreshPrice) or 0
    local usesPP = curShop.refreshUsesProducePoint == true or refreshPrice > 0
    if not usesPP or refreshPrice <= 0 then
        return false, "not_pp_refresh", 0
    end
    if type(curShop.refreshRemainCount) == "number" and curShop.refreshRemainCount == 0 then
        return false, "no_refresh_remaining", refreshPrice
    end
    local minTarget = min_shop_target_price(curShop.items)
    local ppAfter = pp - refreshPrice
    if pp < refreshPrice or ppAfter < reservePP + minTarget then
        return false, "insufficient_pp_after_refresh", refreshPrice
    end
    if type(solverRes) == "table" and type(solverRes.shopRefresh) == "table" then
        local sr = solverRes.shopRefresh
        -- Pre-solve snapshots can briefly report refreshReady=false while the
        -- shop intro fade finishes; if the fresh post-solve shop is now ready,
        -- fall through to the live policy instead of honoring stale disable.
        if not (sr.reason == "refresh_disabled" and curShop.refreshEnabled == true and curShop.refreshReady ~= false) then
            return sr.recommend == true, tostring(sr.reason or "solver"), refreshPrice
        end
    end
    if spendDays == 0 then
        return true, "pre_final_leftover_pp", refreshPrice
    end
    if type(spendDays) == "number" and spendDays > 0
        and refreshCount == 0 and refreshPrice <= 50 and ppAfter >= reservePP + 180 then
        return true, "abundant_pp_cheap_refresh", refreshPrice
    end
    return false, "conserve_pp_for_future_shops", refreshPrice
end

local function is_shop_exit_confirm_layer(layer)
    return type(layer) == "string" and (
        layer:find("SimpleSheet") ~= nil
        or layer:find("^ScheduleShopExit") ~= nil
        or layer == "ProduceShopEndWarningSheetPresenter"
    )
end

local function future_spend_days_before_final(ps)
    if type(ps) ~= "table" or type(ps.stepNumber) ~= "number" then return nil end
    local days = ps.deckContext and ps.deckContext.remaining
    if type(days) ~= "table" then return nil end
    local finalDay
    for day, options in pairs(days) do
        local d = tonumber(day)
        if d and d > ps.stepNumber then
            for _, option in ipairs(options or {}) do
                if option == "AuditionFinal|exam" and (not finalDay or d < finalDay) then
                    finalDay = d
                end
            end
        end
    end
    if not finalDay then return nil end
    local count = 0
    for day, options in pairs(days) do
        local d = tonumber(day)
        if d and d > ps.stepNumber and d < finalDay then
            for _, option in ipairs(options or {}) do
                if option:sub(-5) == "|shop" or option:sub(-10) == "|customize" or option:sub(-9) == "|interval" then
                    count = count + 1
                    break
                end
            end
        end
    end
    return count
end

function M.handle_shop(shop, cfg, ps, trace)
    cfg = cfg or {}
    local buyCount = 0
    local refreshCount = 0
    local baseReservePP = cfg.shopReservePP or 40
    local maxRefreshes = math.max(0, math.floor(tonumber(cfg.maxShopRefreshes) or 4))
    if trace then trace:observe(ps, "before_shop") end
    local row <close> = cfg.recordDeckDecisions and capture("shop", shop, ps, trace)
    if row then
        row.reservePP = baseReservePP
        row.decision.action = "leave"
    end

    local solverMode = cfg.useDeckSolver and pilot.solver and pilot.solver.choose_deck_mutation
        and supported_deck_scenario(ps)
    local maxPasses = solverMode and (24 + maxRefreshes * 4) or (16 + maxRefreshes)
    local curShop = shop
    local curPs = ps
    local prevPP
    local lastBuyMeta
    local drinksBlocked = false
    local disabledIndices = {}
    local disabledReplans = 0

    for pass = 1, maxPasses do
        if pass > 1 then
            if not pilot.read or not pilot.read.produce_shop or not pilot.read.produce_state then break end
            local settled = wait_shop_progress(prevPP, lastBuyMeta, 4000, true)
            if not settled or settled.kind ~= "progressed" then
                break
            end
            local nextShop = settled.shop
            local nextPs = pilot.read.produce_state(
                (solverMode or cfg.recordDeckDecisions)
                and { includeDeckContext = true, includeDeckForecast = true } or nil
            )
            local stCheck = settled.state or pilot.state()
            if stCheck.errorSheetActive or stCheck.layersActive
                or not nextShop or not nextShop.shopScreenOpen
                or not same_step(ps, nextPs)
                or type(nextShop.producePoint) ~= "number" then
                break
            end
            curShop = nextShop
            curPs = nextPs
            lastBuyMeta = nil
        end

        local pp = curShop.producePoint or 0
        local items = curShop.items or {}
        local spendDays = future_spend_days_before_final(curPs)
        local lastShop = spendDays == 0
        local reservePP = lastShop and 0 or baseReservePP
        if row and pass == 1 then row.reservePP = reservePP end

        local isDrinkFull = (curPs and curPs.isDrinkMax == true)
            and (type(curPs.drinks) == "table" and #curPs.drinks > 0)
        local minHeldDrink = isDrinkFull and min_held_drink_score(curPs, cfg) or nil

        local shopPs = curPs
        local isIntervalShop = (curShop.shopKind == "interval")
            or (tostring(shopPs and shopPs.stepType or "") == "Interval")
        local preStamina = tonumber(shopPs and shopPs.stamina)
        local preMaxStamina = tonumber(shopPs and shopPs.maxStamina)
        local preStaminaTarget = (preMaxStamina ~= nil and preMaxStamina > 0)
            and (isIntervalShop and math.ceil(preMaxStamina * 0.78) or (preMaxStamina - 4))
            or nil
        local hasUrgentIntervalStamina = false
        if isIntervalShop and preStamina ~= nil and preStaminaTarget ~= nil and preStamina < preStaminaTarget then
            for _, it in ipairs(items) do
                if is_shop_stamina_item(it) and is_shop_item_buyable(it) and not disabledIndices[it.index]
                    and (it.price or 999999) >= 0 and (it.price or 999999) <= pp then
                    hasUrgentIntervalStamina = true
                    break
                end
            end
        end

        local solverChoices, solverEvaluated, solverShopRes, postSolveShop
        if solverMode and not hasUrgentIntervalStamina then
            if not has_deck_forecast(shopPs) and pilot.read and pilot.read.produce_state then
                local hasAffordableDeckOpt = false
                for _, it in ipairs(items) do
                    local rt = tostring(it.resourceType or "")
                    local price = it.price or 999999
                    local deckOpt = (rt:find("ProduceCard") ~= nil and not is_shop_service_type(rt))
                        or is_shop_service_type(rt)
                        or is_shop_customize_item(it)
                        or (rt:find("Drink", 1, true) ~= nil and not is_blocked_shop_drink(it))
                    if deckOpt and is_shop_item_buyable(it) and not disabledIndices[it.index]
                        and ((price == 0) or (price > 0 and price <= (pp - reservePP))) then
                        hasAffordableDeckOpt = true
                        break
                    end
                end
                local canRefreshPP = curShop.refreshEnabled == true
                    and (curShop.refreshUsesProducePoint == true or (tonumber(curShop.refreshPrice) or 0) > 0)
                if hasAffordableDeckOpt or canRefreshPP then
                    local okRead, fullPs = pcall(pilot.read.produce_state, { includeDeckContext = true, includeDeckForecast = true })
                    if okRead then
                        shopPs = fullPs
                        local updatedSpend = future_spend_days_before_final(shopPs)
                        if updatedSpend ~= nil then
                            spendDays = updatedSpend
                            lastShop = spendDays == 0
                            reservePP = lastShop and 0 or baseReservePP
                            if row and pass == 1 then row.reservePP = reservePP end
                        end
                    end
                end
            end
            if has_deck_forecast(shopPs) then
                local solverShop = clone_shop_excluding_disabled(curShop, disabledIndices, drinksBlocked)
                local okShop, resShop = pcall(pilot.solver.choose_deck_mutation, {
                    kind = "shop",
                    state = shopPs,
                    shop = solverShop,
                    reservePP = reservePP,
                    includeServices = true,
                    refreshCount = refreshCount,
                    maxShopRefreshes = maxRefreshes,
                })
                if okShop and type(resShop) == "table" then
                    -- The solver yields. Re-read live step and shop state before
                    -- acting so a stale/changed shop or PP balance never buys.
                    local livePs = pilot.read.produce_state()
                    local liveShop = pilot.read.produce_shop and pilot.read.produce_shop()
                    if not same_step(shopPs, livePs) or not liveShop or not liveShop.shopScreenOpen
                        or liveShop.producePoint ~= pp then
                        if pass == 1 then return false, "shop changed during solver" end
                        break
                    end
                    postSolveShop = liveShop
                    solverShopRes = resShop
                    if type(resShop.effectiveReservePP) == "number" then
                        reservePP = resShop.effectiveReservePP
                    end
                    if row then
                        row.passes = row.passes or {}
                        row.passes[#row.passes + 1] = {
                            pass = pass,
                            pp = pp,
                            stamina = tonumber(shopPs and shopPs.stamina),
                            refreshCount = refreshCount,
                            mean = resShop,
                        }
                        local hasRankings = type(resShop.rankings) == "table" and #resShop.rankings > 0
                        if row.mean == nil
                            or resShop.action == "buy"
                            or (row.mean.action ~= "buy" and hasRankings) then
                            row.mean = resShop
                        end
                    end
                    solverChoices = {}
                    solverEvaluated = {}
                    local skipUtil = (resShop.skip and resShop.skip.utility) or 0
                    local skipRaw = (resShop.skip and resShop.skip.rawMean) or -1e18
                    for rankIdx, r in ipairs(resShop.rankings or {}) do
                        if type(r.index) == "number" then
                            solverEvaluated[r.index] = true
                            local u = r.utility or -1e9
                            local beatsSkip = (resShop.action == "buy") and (
                                (u > skipUtil)
                                or (u == skipUtil and (r.rawMean or -1e18) > skipRaw)
                            )
                            if beatsSkip then
                                -- Preserve true solver utility ordering directly above Skip
                                -- (unified across cards, drinks, upgrades, deletes, changes, customizes).
                                local delta = u - skipUtil
                                solverChoices[r.index] = 10000 + delta + math.max(0, 1 - (rankIdx - 1) * 1e-4)
                            end
                        end
                    end
                    if resShop.action == "buy" and type(resShop.index) == "number" and solverChoices[resShop.index] == nil then
                        solverChoices[resShop.index] = 10001
                        solverEvaluated[resShop.index] = true
                    end
                    local idxLabel = (type(resShop.index) == "number") and tostring(resShop.index) or "none"
                    pilot.log(string.format("[produce.shop] solver pass=%d action=%s idx=%s reserve=%d (samples=%d, %.0fms)",
                        pass, tostring(resShop.action), idxLabel, reservePP, resShop.samples or 0, resShop.elapsedMs or 0))
                else
                    pilot.warn("[produce.shop] solver fallback: " .. tostring(resShop))
                end
            end
        end

        local curStamina = tonumber(shopPs and shopPs.stamina)
        local curMaxStamina = tonumber(shopPs and shopPs.maxStamina)
        local staminaTarget = (curMaxStamina ~= nil and curMaxStamina > 0)
            and (isIntervalShop and math.ceil(curMaxStamina * 0.78) or (curMaxStamina - 4))
            or nil
        local needsStamina = curStamina ~= nil and staminaTarget ~= nil and curStamina < staminaTarget

        local candidates = {}
        for _, it in ipairs(items) do
            local rt = tostring(it.resourceType or "")
            local isService = is_shop_service_type(rt)
            local isCustomize = is_shop_customize_item(it)
            local isStamina = is_shop_stamina_item(it)
            local isCard = rt:find("ProduceCard") ~= nil and not isService and not isCustomize
            local isDrink = rt:find("ProduceDrink") ~= nil or (rt:find("Drink", 1, true) ~= nil and not isCard)
            local eligible = isCard or isDrink or isCustomize or isStamina or (solverChoices ~= nil and isService)
            if eligible and is_shop_item_buyable(it) and not disabledIndices[it.index] then
                local price = it.price or 999999
                local want = false
                local priority = 0
                if isStamina and needsStamina and price >= 0 and price <= pp then
                    -- ScheduleInterval #10 Stamina recovery FIRST until HP >= 78% max HP,
                    -- before spending PP on CardCustomize, cards, or drinks.
                    want = true
                    priority = 95000 + (staminaTarget - curStamina) * 10
                elseif hasUrgentIntervalStamina then
                    -- Never let other items compete ahead of urgent Interval Stamina recovery.
                    want = false
                elseif isCustomize and price == 0 then
                    -- Interval #9 CardCustomize has 0-PP entry ONLY; actual recipes inside cost
                    -- 40-70+ PP. Only open AFTER HP is safe, PP >= 40, and solver ranked it
                    -- above Skip on the unified utility scale against drinks/cards/services.
                    if not needsStamina and pp >= 40 and solverChoices ~= nil then
                        local solverPri = solverChoices[it.index]
                        if solverPri ~= nil then
                            want = true
                            priority = solverPri
                        end
                    end
                elseif (price == 0) or (price > 0 and price <= (pp - reservePP)) then
                    if isDrink then
                        if not is_blocked_shop_drink(it) then
                            local solverHandledDrinks = solverChoices ~= nil and (
                                (solverShopRes and solverShopRes.drinksEvaluated == true)
                                or (solverEvaluated and solverEvaluated[it.index] == true)
                            )
                            if solverHandledDrinks then
                                local solverPri = solverChoices[it.index]
                                if solverPri ~= nil then
                                    want = true
                                    priority = solverPri
                                end
                            else
                                -- Heuristic fallback only when solver is inactive or did not evaluate drinks.
                                local normRarity = normalize_rarity(it.rarity)
                                local drinkObj = {
                                    id = it.resourceId or "",
                                    name = it.name or "",
                                    rarity = it.rarity or "",
                                    planType = it.planType or "",
                                    description = it.description or "",
                                }
                                local itemDrinkScore = M.score_drink(drinkObj, cfg, shopPs)
                                    + drink_duplicate_penalty(count_held_drink_copies(shopPs, it.resourceId))
                                local ssrCap = lastShop and math.huge or (pp >= 260 and 220 or 140)
                                local srCap = lastShop and 180 or (pp >= 260 and 140 or 100)
                                local priceOk = (normRarity == "Ssr" and price <= ssrCap)
                                    or (normRarity == "Sr" and price <= srCap)
                                    or (price <= 80)
                                    or (it.discount == true)
                                if priceOk then
                                    if isDrinkFull and minHeldDrink ~= nil then
                                        if itemDrinkScore > minHeldDrink + 20 then
                                            want = true
                                        end
                                    else
                                        want = true
                                    end
                                end
                                priority = itemDrinkScore + (it.discount and 20 or 0)
                            end
                        end
                    elseif isCard or isService or isCustomize then
                        if solverChoices ~= nil then
                            local solverPri = solverChoices[it.index]
                            if solverPri ~= nil then
                                want = true
                                priority = solverPri
                            end
                        elseif isCard and (it.discount or ((it.upgradeCount or 0) > 0 and price <= 140)) then
                            want = true
                            local cardRarity = normalize_rarity(it.rarity)
                            local rarityBonus = ((cfg.rarityScore and cfg.rarityScore[cardRarity]) or (cardRarity == "Legend" and 55) or 10) * 1.5
                            priority = 60 + rarityBonus + (it.upgradeCount or 0) * 20 + (it.discount and 15 or 0)
                        end
                    end
                end
                if want then
                    candidates[#candidates + 1] = { item = it, price = price, priority = priority }
                    if row and pass == 1 then row.scores[#row.scores + 1] = { index = it.index, score = priority } end
                end
            end
        end

        table.sort(candidates, function(a, b)
            if a.priority ~= b.priority then
                return a.priority > b.priority
            end
            return (a.item.index or 0) < (b.item.index or 0)
        end)

        local live = postSolveShop or curShop
        local boughtThisPass = false
        local hadDisabledSkip = false
        local abortLoop = false
        for rank, cand in ipairs(candidates) do
            local it = cand.item
            local price = cand.price
            local rt = tostring(it.resourceType or "")
            local drink = rt:find("Drink", 1, true) ~= nil
            local service = is_shop_service_type(rt)
            local customizeService = is_shop_customize_item(it)
            local staminaItem = is_shop_stamina_item(it)
            local canAffordLive = (price == 0)
                or (staminaItem and price <= pp)
                or (price <= pp - reservePP)
            if canAffordLive and not (drink and drinksBlocked) and not disabledIndices[it.index]
                and ((not postSolveShop and live == curShop) or still_offered(live, it)) then
                local staminaCount = staminaItem
                    and compute_stamina_buy_count(it, curStamina, curMaxStamina, staminaTarget, pp, reservePP)
                    or 1
                pilot.log(string.format(
                    "[produce.shop] buying #%d (pos=%d) [%s] %s (%d PP%s)",
                    it.index or 0, it.position or 0, tostring(it.rarity or ""), it.name or "?", price,
                    staminaItem and string.format(" x%d = %d PP", staminaCount, price * staminaCount) or ""
                ))
                local attempt = {
                    decisionId = row and row.decisionId,
                    pass = pass,
                    action = "buy", index = it.index or 0, resourceType = it.resourceType,
                    resourceId = it.resourceId, upgradeCount = it.upgradeCount, stepNumber = shopPs and shopPs.stepNumber,
                    price = price, count = staminaCount, totalCost = price * staminaCount,
                    confirmRequested = false,
                    mean = solverShopRes,
                }
                if row then
                    row.attempts = row.attempts or {}
                    row.decision = attempt
                    row.attempts[#row.attempts + 1] = attempt
                end
                local res = pilot.act.produce_shop_buy({ index = it.index or 0 })
                local msg = tostring(res and res.message or "")
                local clicked = msg:find("produce shop buy clicked", 1, true) ~= nil
                attempt.message = msg
                attempt.buyClicked = clicked
                pilot.log("[produce.shop] -> " .. msg)
                if not clicked then
                    pilot.sleep(500)
                    if not definitely_not_bought(msg) then
                        abortLoop = true
                        break
                    end
                    disabledIndices[it.index] = true
                    hadDisabledSkip = true
                    if row and buyCount == 0 then row.decision = { action = "leave", reason = "not_purchased" } end
                    if drink and isDrinkFull and msg:find("^SHOP_BUY_DISABLED:") then drinksBlocked = true end
                    live = pilot.read.produce_shop()
                    if not live or not live.shopScreenOpen or not live.producePoint or live.producePoint ~= pp then
                        abortLoop = true
                        break
                    end
                    if rank == #candidates then break end
                    goto next_item
                end
                -- Wait for ShopConfirm sheet, ProduceStaminaRecoverSheetPresenter, card selector overlay,
                -- or ProduceCustomizeCardSelectorOverlayPresenter / ScheduleCustomize (Interval #9).
                local confirmed, handledSelector, custExecuted, idleAfterSelect, idleAfterConfirm, idleDirect = false, false, false, 0, 0, 0
                local needsOverlay = service or customizeService
                local waitTicks = customizeService and 45 or (service and 24 or 10)
                local custProgress = {}
                for _ = 1, waitTicks do
                    pilot.sleep(350)
                    local st = pilot.state()
                    if st.errorSheetActive then
                        abortLoop = true
                        break
                    end
                    local top = tostring(st.topLayer or "")
                    if st.layersActive and is_shop_confirm_layer(top) then
                        if st.sheetReady ~= false then
                            pilot.sleep(250)
                            attempt.confirmRequested = true
                            local cfParams = { expectedLayer = top }
                            if top == "ProduceStaminaRecoverSheetPresenter" then
                                cfParams.count = staminaCount
                                cfParams.expectedPrice = price
                                cfParams.expectedPP = pp
                                cfParams.expectedTotalCost = price * staminaCount
                            end
                            local cf = pilot.act.sheet_confirm(cfParams)
                            local cfMsg = tostring(cf and cf.message or "")
                            attempt.confirmMessage = cfMsg
                            pilot.log("[produce.shop] confirm -> " .. cfMsg)
                            if (cf and cf.status == "requested")
                                or cfMsg:find("sheet_confirmed", 1, true) ~= nil
                                or cfMsg == "" then
                                confirmed = true
                                pilot.sleep(300)
                                pcall(function() pilot.wait.loading_done(10000) end)
                                if not needsOverlay or handledSelector then break end
                            elseif cfMsg:find("not ready", 1, true) == nil and cfMsg:find("blocked:", 1, true) == nil then
                                abortLoop = true
                                break
                            end
                        end
                    elseif service and not handledSelector and st.layersActive and is_shop_selector_layer(top) then
                        local ex = pilot.read.exam_state and pilot.read.exam_state()
                        local sel = ex and not ex.active and ex.selectOverlay
                        if sel and sel.active and sel.cards and #sel.cards > 0 then
                            local okSel, selErr = M.handle_card_selector(
                                top, sel, cfg, trace or { checkpoint = function() end }, shopPs
                            )
                            attempt.selectorHandled = okSel
                            attempt.selectorLayer = top
                            if not okSel then
                                pilot.warn("[produce.shop] service selector failed: " .. tostring(selErr))
                                abortLoop = true
                                break
                            end
                            handledSelector = true
                            pilot.sleep(500)
                            pcall(function() pilot.wait.loading_done(10000) end)
                        end
                    elseif customizeService and ((st.layersActive and top == "ProduceCustomizeCardSelectorOverlayPresenter")
                        or st.screen == "ScheduleCustomize") then
                        local cards = pilot.read.produce_cards and pilot.read.produce_cards()
                        if cards and (cards.overlayOpen or cards.customizeScreenOpen) then
                            local okCust, custMsg = M.handle_customize(cards, custProgress, cfg, shopPs)
                            attempt.customizeHandled = okCust
                            attempt.customizeMessage = custMsg
                            if okCust then
                                handledSelector = true
                                local didExecute = custMsg and (custMsg:find("^customize execute clicked")
                                    or custMsg:find("^customize overlay execute requested"))
                                if didExecute or (custMsg and custMsg:find("^customize go_next clicked")) then
                                    pilot.sleep(500)
                                    pcall(function() pilot.wait.loading_done(10000) end)
                                end
                                if didExecute then
                                    custExecuted = true
                                    -- Clear cached solver decisions and refresh deck state so a
                                    -- multi-use overlay (remainCount = 2 -> 1) never evaluates stale cards.
                                    custProgress.solvedCard = nil
                                    custProgress.solvedCustomize = nil
                                    M.handle_card_change(pilot.state())
                                    if pilot.read and pilot.read.produce_state then
                                        local okFresh, freshPs = pcall(pilot.read.produce_state, {
                                            includeDeckContext = true, includeDeckForecast = true,
                                        })
                                        if okFresh and same_step(ps, freshPs) then
                                            shopPs = freshPs
                                        end
                                    end
                                end
                            end
                        elseif M.handle_card_change(st) then
                            pilot.sleep(400)
                            if pilot.read and pilot.read.produce_state then
                                local okFresh, freshPs = pcall(pilot.read.produce_state, {
                                    includeDeckContext = true, includeDeckForecast = true,
                                })
                                if okFresh and same_step(ps, freshPs) then
                                    shopPs = freshPs
                                end
                            end
                        end
                    elseif needsOverlay and M.handle_card_change(st) then
                        pilot.sleep(400)
                    elseif confirmed and not st.layersActive and not st.loading then
                        if not needsOverlay or handledSelector then
                            break
                        end
                        idleAfterConfirm = idleAfterConfirm + 1
                        local postShop = pilot.read.produce_shop and pilot.read.produce_shop()
                        if (postShop and type(postShop.producePoint) == "number" and postShop.producePoint < pp)
                            or idleAfterConfirm >= 3 then
                            break
                        end
                    elseif handledSelector and not st.layersActive and not st.loading then
                        idleAfterSelect = idleAfterSelect + 1
                        local postShop = pilot.read.produce_shop and pilot.read.produce_shop()
                        local afterSlot = find_shop_slot(postShop, it.index)
                        local freeProgressed = price == 0 and (
                            afterSlot == nil or afterSlot.purchased == true or afterSlot.canBuy == false
                            or (type(it.remainCount) == "number" and type(afterSlot.remainCount) == "number"
                                and afterSlot.remainCount < it.remainCount)
                        )
                        if freeProgressed
                            or (postShop and type(postShop.producePoint) == "number" and postShop.producePoint < pp)
                            or idleAfterSelect >= 3 then
                            break
                        end
                    elseif staminaItem and not st.layersActive and not st.loading then
                        -- Stamina recovery may execute directly without opening a confirm sheet.
                        idleDirect = idleDirect + 1
                        local postShop = pilot.read.produce_shop and pilot.read.produce_shop()
                        if postShop and type(postShop.producePoint) == "number" and postShop.producePoint < pp then
                            confirmed = true
                            break
                        end
                        if idleDirect >= 3 then break end
                    end
                end
                if abortLoop then
                    break
                end
                if not confirmed and not handledSelector then
                    pilot.warn(string.format("[produce.shop] buy #%d (%s) produced neither confirm nor selector -> stopping loop",
                        it.index or 0, rt))
                    abortLoop = true
                    break
                end
                local buyMeta = {
                    price = price,
                    index = it.index,
                    remainCount = it.remainCount,
                    isStamina = staminaItem,
                    prevStamina = curStamina,
                    count = staminaCount,
                }
                if confirmed or custExecuted or (service and handledSelector) then
                    if confirmed and not needsOverlay then
                        pcall(function() pilot.wait.loading_done(10000) end)
                    end
                    local postWait = wait_shop_progress(pp, buyMeta, 4000, false)
                    if postWait and postWait.kind == "error" then
                        abortLoop = true
                        break
                    end
                end
                -- Clear any acquisition overlay / difference view / DrinkMax sheet before next pass or exit.
                local serviceSettleChecked = false
                for _ = 1, 8 do
                    local st2 = pilot.state()
                    if st2.errorSheetActive then
                        abortLoop = true
                        break
                    end
                    if st2.loading then
                        pcall(function() pilot.wait.loading_done(10000) end)
                        pilot.sleep(300)
                    elseif st2.layersActive and tostring(st2.topLayer or ""):find("ProduceDrinkMax") then
                        M.handle_drink_max(cfg, shopPs, trace)
                        pilot.sleep(400)
                    elseif needsOverlay and M.handle_card_change(st2) then
                        pilot.sleep(400)
                    else
                        local adv = pilot.act.produce_advance()
                        local advMsg = tostring(adv and adv.message or "")
                        if advMsg == "nothing to advance" then
                            if needsOverlay and not serviceSettleChecked
                                and (st2.screen == "ScheduleShop" or st2.screen == "ScheduleInterval")
                                and not st2.layersActive and pilot.read and pilot.read.find then
                                serviceSettleChecked = true
                                pilot.sleep(350)
                            else
                                break
                            end
                        else
                            pilot.sleep(500)
                        end
                    end
                end
                if customizeService and not custExecuted then
                    -- Interval #9 overlay exited via Skip without executing a recipe:
                    -- disable slot #9 on this shelf so we evaluate remaining items/refresh instead of looping.
                    attempt.customizeSkipped = true
                    disabledIndices[it.index] = true
                    hadDisabledSkip = true
                    if row and buyCount == 0 then row.decision = { action = "leave", reason = "customize_skipped" } end
                    break
                end
                buyCount = buyCount + 1
                boughtThisPass = true
                prevPP = pp
                lastBuyMeta = buyMeta
                if trace and row then
                    local post = trace:checkpoint("shop", attempt)
                    attempt.observedPP = post and post.producePoint
                end
                break
            end
            ::next_item::
        end

        if abortLoop then
            break
        end

        if boughtThisPass and not solverMode and not (lastBuyMeta and (lastBuyMeta.price == 0 or lastBuyMeta.isStamina)) then
            break
        end

        if not boughtThisPass then
            if hadDisabledSkip and solverMode and disabledReplans < 3 then
                -- Re-evaluate the remaining shelf excluding disabled slots so leftover PP
                -- is never stranded behind a stale `buy_current_shelf_first`.
                disabledReplans = disabledReplans + 1
                prevPP = pp
                lastBuyMeta = { kind = "disabled_replan" }
                goto continue_shop_pass
            end
            local refreshSolverRes = hadDisabledSkip and nil or solverShopRes
            local wantRefresh, refReason, refreshPrice = should_refresh_shop(
                live, refreshSolverRes, pp, reservePP, spendDays, refreshCount, maxRefreshes
            )
            if not wantRefresh then
                break
            end
            -- Re-verify clean foreground and fresh shop PP/price immediately before refreshing.
            local stBeforeRef = pilot.state()
            local liveBeforeRef = pilot.read and pilot.read.produce_shop and pilot.read.produce_shop()
            if stBeforeRef.loading or stBeforeRef.errorSheetActive or stBeforeRef.layersActive
                or not liveBeforeRef or not liveBeforeRef.shopScreenOpen
                or liveBeforeRef.producePoint ~= pp
                or liveBeforeRef.refreshEnabled ~= true
                or (tonumber(liveBeforeRef.refreshPrice) or 0) ~= refreshPrice then
                pilot.warn("[produce.shop] shop state changed before PP refresh -> stopping")
                break
            end

            pilot.log(string.format(
                "[produce.shop] PP refresh #%d/%d (price=%d, pp=%d, reserve=%d, reason=%s)",
                refreshCount + 1, maxRefreshes, refreshPrice, pp, reservePP, tostring(refReason)
            ))
            local refAttempt = {
                decisionId = row and row.decisionId,
                action = "refresh",
                shopKind = liveBeforeRef.shopKind or curShop.shopKind,
                expectedPrice = refreshPrice,
                expectedPP = pp,
                reason = refReason,
                refreshIndex = refreshCount + 1,
                stepNumber = shopPs and shopPs.stepNumber,
                confirmRequested = false,
                ppDropped = false,
            }
            if row then
                row.refreshes = row.refreshes or {}
                row.attempts = row.attempts or {}
                row.refreshes[#row.refreshes + 1] = refAttempt
                row.attempts[#row.attempts + 1] = refAttempt
                if buyCount == 0 then row.decision = refAttempt end
            end

            local refRes = pilot.act.produce_shop_refresh({
                expectedPrice = refreshPrice,
                expectedPP = pp,
                expectedShopKind = liveBeforeRef.shopKind or curShop.shopKind,
            })
            local refMsg = tostring(refRes and refRes.message or "")
            local refStatus = tostring(refRes and refRes.status or "")
            refAttempt.status = refStatus
            refAttempt.message = refMsg
            pilot.log("[produce.shop] refresh -> " .. refStatus .. ": " .. refMsg)
            if refStatus ~= "requested" and refStatus ~= "completed" then
                break
            end

            -- Handle ScheduleIntervalRerollConfirmSheetPresenter / ScheduleShopRerollConfirmSheetPresenter
            -- or direct PP drop when skip-confirm is active, then verify strict PP decrease.
            local refConfirmed, refDropped, postRefShop = false, false, nil
            local idleTicks = 0
            for _ = 1, 14 do
                pilot.sleep(350)
                local stRef = pilot.state()
                if stRef.errorSheetActive then
                    abortLoop = true
                    break
                end
                if stRef.loading then
                    pcall(function() pilot.wait.loading_done(10000) end)
                else
                    local topRef = tostring(stRef.topLayer or "")
                    if stRef.layersActive and (topRef == "ScheduleIntervalRerollConfirmSheetPresenter"
                        or topRef == "ScheduleShopRerollConfirmSheetPresenter") then
                        if not refConfirmed and stRef.sheetReady ~= false then
                            pilot.sleep(250)
                            refAttempt.confirmRequested = true
                            local cf = pilot.act.sheet_confirm({
                                expectedLayer = topRef,
                                expectedPrice = refreshPrice,
                                expectedPP = pp,
                            })
                            local cfMsg = tostring(cf and cf.message or "")
                            refAttempt.confirmMessage = cfMsg
                            pilot.log("[produce.shop] refresh confirm -> " .. cfMsg)
                            if (cf and cf.status == "requested")
                                or cfMsg:find("sheet_confirmed", 1, true) ~= nil
                                or cfMsg == "" then
                                refConfirmed = true
                                pilot.sleep(600)
                                pcall(function() pilot.wait.loading_done(10000) end)
                            elseif cfMsg:find("not ready", 1, true) == nil and cfMsg:find("blocked:", 1, true) == nil then
                                abortLoop = true
                                break
                            end
                        end
                    elseif stRef.layersActive then
                        pilot.warn("[produce.shop] unexpected overlay after refresh: " .. topRef)
                        abortLoop = true
                        break
                    else
                        postRefShop = pilot.read and pilot.read.produce_shop and pilot.read.produce_shop()
                        if postRefShop and postRefShop.shopScreenOpen
                            and type(postRefShop.producePoint) == "number"
                            and postRefShop.producePoint < pp then
                            refDropped = true
                            break
                        end
                        idleTicks = idleTicks + 1
                        if (refConfirmed and idleTicks >= 3) or idleTicks >= 4 then
                            break
                        end
                    end
                end
            end

            if abortLoop then
                break
            end
            pcall(function() pilot.wait.loading_done(10000) end)
            if refConfirmed and not refDropped then
                local wRef = wait_shop_progress(pp, { price = refreshPrice }, 4000, true)
                if wRef and wRef.kind == "progressed" and wRef.shop then
                    postRefShop = wRef.shop
                    refDropped = true
                end
            end
            local stAfterRef = pilot.state()
            if not postRefShop and pilot.read and pilot.read.produce_shop then
                postRefShop = pilot.read.produce_shop()
            end
            if stAfterRef.errorSheetActive or stAfterRef.layersActive
                or not postRefShop or not postRefShop.shopScreenOpen
                or type(postRefShop.producePoint) ~= "number"
                or postRefShop.producePoint >= pp then
                pilot.warn(string.format(
                    "[produce.shop] PP refresh did not strictly reduce PP (before=%d, after=%s) -> stopping",
                    pp, tostring(postRefShop and postRefShop.producePoint)
                ))
                break
            end

            refreshCount = refreshCount + 1
            prevPP = pp
            disabledIndices = {}
            disabledReplans = 0
            lastBuyMeta = { price = refreshPrice }
            refAttempt.observedPP = postRefShop.producePoint
            refAttempt.ppDropped = true
            if trace and row then
                trace:checkpoint("shop_refresh", refAttempt)
            end
        end
        ::continue_shop_pass::
    end

    local buyClicked = buyCount > 0
    local stBeforeExit = pilot.state()
    if stBeforeExit.errorSheetActive or stBeforeExit.layersActive then
        pilot.warn(string.format("[produce.shop] skipping shop exit while overlay/error active (layer=%s, buys=%d)",
            tostring(stBeforeExit.topLayer or ""), buyCount))
        return false, "shop overlay active before exit"
    end
    pilot.log(string.format("[produce.shop] exiting shop (buyClicked=%s, buys=%d, refreshes=%d)",
        tostring(buyClicked), buyCount, refreshCount))
    pilot.act.produce_shop_exit()
    pilot.sleep(1000)
    local stExit = pilot.state()
    if stExit.layersActive and is_shop_exit_confirm_layer(stExit.topLayer) then
        pilot.act.sheet_confirm({ expectedLayer = stExit.topLayer })
        pilot.sleep(1200)
    end
    pcall(function() pilot.wait.event("state_changed", { timeout_ms = 6000 }) end)
    pcall(function() pilot.wait.loading_done(12000) end)
    if trace and trace.started then trace:checkpoint("after_shop") end
    return true, string.format("shop handled (buyClicked=%s, buys=%d, refreshes=%d)",
        tostring(buyClicked), buyCount, refreshCount)
end

function M.handle_outing(outing, ps)
    local options = outing.options or {}
    if #options == 0 then return false, "no outing options" end
    local stamina = (ps and ps.stamina) or 20
    local maxStamina = math.max(1, (ps and ps.maxStamina) or 30)
    local ratio = stamina / maxStamina

    local best = options[1]
    local bestScore = -1e9
    for _, o in ipairs(options) do
        local sc = (o.producePoint or 0) * 0.4 + (o.fanVoteValue or 0) * 0.05
        local stDelta = o.stamina or 0
        if stDelta > 0 then
            sc = sc + stDelta * (ratio < 0.6 and 4.0 or 1.5)
        elseif stDelta < 0 then
            sc = sc + stDelta * (ratio < 0.45 and 3.5 or 1.0)
        end
        if sc > bestScore then
            bestScore = sc
            best = o
        end
    end

    pilot.log(string.format("[produce.outing] choosing %s (%s)", tostring(best.type), tostring(best.name)))
    local res = pilot.act.produce_outing_choose({ businessType = best.type, index = best.index or 1 })
    local msg = tostring(res and res.message or "")
    pilot.log("[produce.outing] -> " .. msg)
    if not res or not msg:find("requested", 1, true) then
        pilot.warn("[produce.outing] choose failed: " .. (msg ~= "" and msg or "empty response"))
        return false, msg ~= "" and msg or "produce_outing_choose failed"
    end
    pilot.sleep(700)
    pcall(function() pilot.wait.loading_done(10000) end)
    for _ = 1, 12 do
        local chk = pilot.read.produce_outing()
        if not chk or not chk.outingScreenOpen then break end
        pilot.sleep(300)
    end
    return true, "outing chose " .. tostring(best.type), best
end

local customizeSheets = {
    SimpleSheetPresenter = true,
    ScheduleCustomizeExecuteSheetPresenter = true,
    ProduceCustomizeConfirmSheetPresenter = true,
    ProduceReferenceConfirmSheetPresenter = true,
}

local function collect_affordable_customize_numbers(cards)
    if type(cards) ~= "table" then return nil end
    if type(cards.eligibleCardNumbers) == "table" and #cards.eligibleCardNumbers > 0 then
        return cards.eligibleCardNumbers
    end
    if type(cards.affordableCardNumbers) == "table" and #cards.affordableCardNumbers > 0 then
        return cards.affordableCardNumbers
    end
    local out = {}
    for _, c in ipairs(cards.cards or {}) do
        if type(c) == "table" and not c.deleted and c.canCustomize == true
            and c.category ~= "Trouble" and type(c.number) == "number" and c.number > 0 then
            out[#out + 1] = c.number
        end
    end
    return #out > 0 and out or nil
end

local function solve_customize_card(cards, remain, progress, cfg, ps)
    if not (cfg and cfg.useDeckSolver and pilot.solver and pilot.solver.choose_deck_mutation) then
        return nil, false
    end
    local numbers = collect_affordable_customize_numbers(cards)
    if not numbers or #numbers == 0 then return nil, false end
    local cacheKey = string.format("select_card:%d:%s", remain, table.concat(numbers, ","))
    if progress.solvedCard and progress.solvedCard.key == cacheKey then
        return progress.solvedCard.targetCardNumber, progress.solvedCard.skip == true
    end
    if ps == nil and pilot.read and pilot.read.produce_state then
        local okRead, live = pcall(pilot.read.produce_state, { includeDeckContext = true, includeDeckForecast = true })
        if okRead then ps = live end
    end
    if not has_deck_forecast(ps) then return nil, false end
    local allowSkip = type(cards) == "table" and cards.overlayOpen == true
    local availablePP = (ps and type(ps.producePoint) == "number") and ps.producePoint or nil
    local ok, res = pcall(pilot.solver.choose_deck_mutation, {
        kind = "customize",
        state = ps,
        cardNumbers = numbers,
        allowSkip = allowSkip,
        availablePP = availablePP,
    })
    if not ok or type(res) ~= "table" then
        pilot.warn("[produce.customize] select_card solver fallback: " .. tostring(res))
        return nil, false
    end
    if allowSkip and res.action == "skip" then
        progress.solvedCard = { key = cacheKey, targetCardNumber = nil, skip = true, result = res }
        pilot.log(string.format("[produce.customize] solver select_card -> skip (pp=%s, samples=%d, %.0fms)",
            tostring(availablePP), res.samples or 0, res.elapsedMs or 0))
        return nil, true
    end
    local target = tonumber(res.cardNumber)
    if not target or not math.tointeger(target) or target <= 0 then return nil, false end
    local allowed = false
    for _, n in ipairs(numbers) do
        if n == target then allowed = true; break end
    end
    if not allowed then return nil, false end
    progress.solvedCard = { key = cacheKey, targetCardNumber = target, skip = false, result = res }
    pilot.log(string.format("[produce.customize] solver select_card -> card=#%d %s recipe=#%d (samples=%d, %.0fms)",
        target, tostring(res.cardId or ""), tonumber(res.customizeIndex) or 0, res.samples or 0, res.elapsedMs or 0))
    return target, false
end

local function solve_customize_index(phase, number, level, remain, progress, cfg, ps, cards)
    if (phase ~= "select_option" and phase ~= "overlay") or number <= 0 then
        return 0
    end
    if not (cfg and cfg.useDeckSolver and pilot.solver and pilot.solver.choose_deck_mutation) then
        return 0
    end
    local cacheKey = string.format("%s:%d:%d:%d", phase, number, level, remain)
    if progress.solvedCustomize and progress.solvedCustomize.key == cacheKey then
        return progress.solvedCustomize.index
    end
    if ps == nil and pilot.read and pilot.read.produce_state then
        local okRead, live = pcall(pilot.read.produce_state, { includeDeckContext = true, includeDeckForecast = true })
        if okRead then ps = live end
    end
    if not has_deck_forecast(ps) then return 0 end
    local allowSkip = phase == "overlay" or (type(cards) == "table" and cards.overlayOpen == true)
    local availablePP = (ps and type(ps.producePoint) == "number") and ps.producePoint or nil
    local availSet
    local customizeOptions
    if type(cards) == "table" and type(cards.customizeOptions) == "table" and #cards.customizeOptions > 0 then
        availSet = {}
        customizeOptions = {}
        for _, opt in ipairs(cards.customizeOptions) do
            if type(opt) == "table" and type(opt.index) == "number" then
                local optAvail = opt.available ~= false and opt.locked ~= true and opt.lackCost ~= true
                if optAvail then availSet[opt.index] = true end
                customizeOptions[#customizeOptions + 1] = {
                    index = opt.index,
                    cost = tonumber(opt.cost),
                    available = optAvail,
                    locked = opt.locked == true or opt.lackCost == true,
                }
            end
        end
    end
    local req = {
        kind = "customize",
        state = ps,
        cardNumber = number,
        allowSkip = allowSkip,
        availablePP = availablePP,
    }
    if customizeOptions and #customizeOptions > 0 then
        req.customizeOptions = customizeOptions
    end
    local ok, res = pcall(pilot.solver.choose_deck_mutation, req)
    if not ok or type(res) ~= "table" then
        pilot.warn("[produce.customize] solver fallback: " .. tostring(res))
        return 0
    end
    if allowSkip and res.action == "skip" then
        progress.solvedCustomize = { key = cacheKey, index = -1, result = res }
        pilot.log(string.format("[produce.customize] solver card=%d -> skip (pp=%s, samples=%d, %.0fms)",
            number, tostring(availablePP), res.samples or 0, res.elapsedMs or 0))
        return -1
    end
    local idx = tonumber(res.customizeIndex)
    if availSet and next(availSet) and (not idx or not availSet[idx]) and type(res.rankings) == "table" then
        for _, r in ipairs(res.rankings) do
            local candIdx = tonumber(r.customizeIndex)
            if candIdx and availSet[candIdx] then
                idx = candIdx
                break
            end
        end
    end
    if not idx or not math.tointeger(idx) then return 0 end
    if idx < 0 and not allowSkip then
        idx = 0
    end
    progress.solvedCustomize = { key = cacheKey, index = idx, result = res }
    pilot.log(string.format("[produce.customize] solver card=%d -> recipe #%d (action=%s, samples=%d, %.0fms)",
        number, idx, tostring(res.action), res.samples or 0, res.elapsedMs or 0))
    return idx
end

function M.handle_customize(cards, progress, cfg, ps)
    local rawPhase = cards.customizePhase
    local overlayTwoPhase = cards.overlayOpen and (rawPhase == "select_card" or rawPhase == "select_option" or rawPhase == "transition")
    local phase = (cards.overlayOpen and not overlayTwoPhase) and "overlay" or rawPhase
    local remain = cards.remainingCustomizeCount or -1
    local number = cards.selectedCardNumber or 0
    local level = cards.selectedCustomizeCount or 0
    if not cards.overlayOpen or overlayTwoPhase then
        if not cards.overlayOpen and cards.upgradePending then
            return false, "强化效果尚未结算，等待选卡或强化结果"
        end
        if phase ~= "select_card" and phase ~= "select_option" then return false, "customize transitioning" end
        if remain < 0 or (phase == "select_card" and (not cards.customizeListReady
            or cards.affordableCardCount == nil)) then return false, "customize not ready" end
    end
    -- A reward can open its own selector between the inventory read and
    -- submission. Never exit, go back or confirm on behalf of that layer.
    local live = pilot.state()
    local top = live.topLayer
    if live.loading or live.errorSheetActive
        or (cards.overlayOpen and top ~= "ProduceCustomizeCardSelectorOverlayPresenter")
        or (not cards.overlayOpen and (live.screen ~= "ScheduleCustomize" or live.layersActive
            or (top and top ~= "" and top ~= "(none)"))) then
        return false, "customize not in foreground"
    end
    -- A successful callback is not proof of progress. Do not toggle the
    -- same row or pay a second time while the client is still applying it.
    local pending = progress.pending
    if pending then
        local sameCard = pending.phase == phase and pending.cardNumber == number
        local unchanged = sameCard and pending.level == level and pending.remaining == remain
            and pending.index == cards.selectCustomizeIndex and pending.recipe == cards.selectedCustomizeId
            and pending.ready == cards.executeReady
        if pending.exit or (pending.back and pending.phase == phase)
            or (pending.execute and sameCard and level <= pending.level) or unchanged then
            return false, "waiting for " .. pending.message
        end
        progress.pending = nil
    end
    -- 「あとN枚」 is the budget for distinct cards. A paid card can be
    -- improved several times even when there are no new slots left.
    local leave = (phase == "select_card" and cards.affordableCardCount == 0)
        or (phase == "select_option" and cards.selectableOptionCount == 0 and not cards.executeReady)
    local targetCardNumber, skipCard = nil, false
    if not leave and phase == "select_card" then
        targetCardNumber, skipCard = solve_customize_card(cards, remain, progress, cfg, ps)
        if skipCard then leave = true end
    end
    local chosenIndex = leave and -1 or solve_customize_index(phase, number, level, remain, progress, cfg, ps, cards)
    local params = { phase = phase, cardNumber = number, cardCount = level,
        remaining = remain, customizeIndex = chosenIndex }
    if targetCardNumber then
        params.targetCardNumber = targetCardNumber
    end
    local res = pilot.act.produce_customize_choose(params)
    local msg = tostring(res and res.message or "")
    pilot.log(string.format("[produce.customize] phase=%s remain=%d card=%d -> %s", phase, remain, number, msg))
    if msg:find("^customize scrolling") or msg:find("^no customize") or msg:find("^customize blocked:")
        or msg == "BUSY_LOADING" or msg == "customize transitioning" then
        return false, msg
    end
    local execute = msg:find("^customize execute clicked") or msg:find("^customize overlay execute requested")
    local exit = msg:find("^customize go_next clicked")
    progress.pending = { phase = phase, remaining = remain, cardNumber = number, level = level,
        index = cards.selectCustomizeIndex, recipe = cards.selectedCustomizeId, ready = cards.executeReady,
        message = msg, execute = execute, exit = exit, back = msg:find("^customize back clicked") }
    if execute then
        progress.solvedCard = nil
        progress.solvedCustomize = nil
    end
    if execute or exit then
        -- Wait for confirmation sheet (e.g. ProduceReferenceConfirmSheet / exit confirm) or loading
        for _ = 1, 5 do
            pilot.sleep(350)
            local st = pilot.state()
            if st.errorSheetActive or st.loading then break end
            if st.layersActive and st.topLayer and st.topLayer ~= "(none)" then
                if not customizeSheets[st.topLayer] then break end
                pilot.log("[produce.customize] confirming sheet: " .. tostring(st.topLayer))
                pilot.act.sheet_confirm({ expectedLayer = st.topLayer })
                pilot.sleep(700)
                break
            end
        end
        pcall(function() pilot.wait.loading_done(10000) end)
        pilot.sleep(500)
    else
        -- Card selection / Proceed / Option selection / Back animation settle
        pilot.sleep(550)
    end
    return true, msg
end

return M
