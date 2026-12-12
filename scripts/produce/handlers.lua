-- 0-LLM Produce Screen Handlers (Rewards, Events, Shop, Outing, Customize, DrinkMax).

local planner = require("produce.planner")
local M = {}

local DEFAULT_DRINK_RARITY_SCORE = {
    Ssr = 400,
    Sr = 260,
    R = 130,
    N = 40,
}

local function normalize_rarity(raw)
    local s = string.lower(tostring(raw or ""))
    if s == "legend" then return "Legend" end
    if s == "ssr" then return "Ssr" end
    if s == "sr" then return "Sr" end
    if s == "r" then return "R" end
    if s == "n" then return "N" end
    return ""
end

--- Score a produce drink by rarity tier (Ssr > Sr > R > N) plus bounded effect tie-breakers [-10, +70].
function M.score_drink(drink, cfg, ps)
    local rarityTable = (cfg and cfg.drinkRarityScore) or DEFAULT_DRINK_RARITY_SCORE
    local rawRarity = drink and drink.rarity or ""
    local norm = normalize_rarity(rawRarity)
    local tierScore = rarityTable[norm] or rarityTable[rawRarity] or DEFAULT_DRINK_RARITY_SCORE[norm] or 20

    local text = tostring((drink and drink.name) or "") .. " " .. tostring((drink and drink.description) or "")
    local bonus = 0

    -- Extra play / action
    if text:find("スキルカード使用数追加", 1, true)
        or text:find("使用数追加", 1, true)
        or text:find("再行動", 1, true) then
        bonus = bonus + 28
    end
    -- Draw / search / generate / upgrade
    if text:find("引く", 1, true)
        or text:find("ドロー", 1, true)
        or text:find("手札", 1, true)
        or text:find("生成", 1, true)
        or text:find("強化", 1, true) then
        bonus = bonus + 18
    end
    -- Cost 0 / stamina consumption reduction
    if text:find("消費体力0", 1, true)
        or text:find("消費体力減少", 1, true)
        or text:find("消費体力半減", 1, true) then
        bonus = bonus + 16
    end
    -- Score / parameter / stance / buff
    if text:find("スコア", 1, true)
        or text:find("パラメータ", 1, true)
        or text:find("絶好調", 1, true)
        or text:find("好調", 1, true)
        or text:find("集中", 1, true)
        or text:find("好印象", 1, true)
        or text:find("やる気", 1, true)
        or text:find("全力", 1, true) then
        bonus = bonus + 14
    end
    -- Stamina recovery (more valuable when stamina is below 50%)
    if text:find("体力回復", 1, true) or text:find("体力を回復", 1, true) then
        local ratio = 1.0
        if ps and ps.stamina and ps.maxStamina and ps.maxStamina > 0 then
            ratio = ps.stamina / ps.maxStamina
        end
        bonus = bonus + (ratio < 0.5 and 24 or 10)
    end
    -- Plan-specific drinks (Sense / Logic / Anomaly) over Common
    local pt = tostring((drink and (drink.planType or drink.drinkPlanType)) or "")
    if pt == "Sense" or pt == "Logic" or pt == "Anomaly" then
        bonus = bonus + 6
    end

    if bonus < -10 then bonus = -10 end
    if bonus > 70 then bonus = 70 end
    return tierScore + bonus
end

--- Pure helper: pick `discardCount` lowest-quality drink slots to discard.
--- Returns `discardSlots` (array of 0-based `slot`), `discardedItems`, `keptItems`.
function M.pick_drinks_to_discard(items, discardCount, cfg, ps)
    items = items or {}
    local count = math.max(0, math.min(#items, math.floor(discardCount or 0)))

    local seenById = {}
    local scored = {}
    for i, it in ipairs(items) do
        local sc = M.score_drink(it, cfg, ps)
        local id = tostring(it.id or "")
        if id ~= "" then
            local norm = normalize_rarity(it.rarity)
            local dupKey = norm .. "|" .. id
            local prev = seenById[dupKey] or 0
            if prev >= 1 then
                sc = sc - 5
            end
            seenById[dupKey] = prev + 1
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
function M.handle_drink_max(cfg, ps)
    local dm = pilot.read.produce_drink_max()
    for _ = 1, 3 do
        if dm and dm.active and dm.ready ~= false and #(dm.items or {}) > 0 then
            break
        end
        pilot.sleep(350)
        dm = pilot.read.produce_drink_max()
    end

    if not dm or not dm.active or #(dm.items or {}) == 0 then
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
    local minScore = nil
    for _, d in ipairs(ps.drinks) do
        local sc = M.score_drink(d, cfg, ps)
        if minScore == nil or sc < minScore then
            minScore = sc
        end
    end
    return minScore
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
        local drinkObj = {
            id = r.drinkId or r.id or "",
            name = r.name or "",
            rarity = rawDrinkRarity,
            planType = r.drinkPlanType or "",
            description = desc,
        }
        local offeredDrinkScore = M.score_drink(drinkObj, cfg, ps)
        if normDrinkRarity ~= "" then
            -- Scale drink quality onto the reward scale (Ssr ~56-65, Sr ~36-46, R ~18-28, N ~6-15)
            score = score + offeredDrinkScore * 0.14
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

    -- Avoid trouble/negative descriptions
    if desc:find("トラブル") then score = score - 50 end

    return score
end

M.score_reward = score_reward

function M.handle_reward(rw, cfg, ps)
    local rewards = rw.rewards or {}
    if #rewards == 0 then
        return false, "empty reward list"
    end

    local bestIdx = 1
    local bestScore = -1e9
    local bestName = ""
    for _, r in ipairs(rewards) do
        local sc = score_reward(r, cfg, rw.drinkLimitWarning, ps)
        if sc > bestScore then
            bestScore = sc
            bestIdx = r.index or 1
            bestName = r.name or r.cardId or r.drinkId or "?"
        end
    end
    -- Only reroll skill-card rewards when all offered choices are very weak (e.g. only N / trouble cards)
    local isCardReward = tostring(rw.rewardType or ""):find("Card") ~= nil
    if isCardReward and bestScore < 11 and rw.rerollEnabled then
        pilot.log(string.format("[produce.reward] best score %.1f too low -> reroll", bestScore))
        pilot.act.produce_reward_action({ action = "reroll", index = bestIdx })
        pilot.sleep(700)
        return true, "rerolled reward"
    end

    -- If Skip is already checked and ready to confirm, submit it directly (index=0 so we don't re-select a slot)
    if rw.skipChecked and rw.receiveEnabled and rw.receiveReady ~= false then
        local firstId = (rewards[1] and rewards[1].id) or ""
        pilot.log("[produce.reward] confirming already-checked skip")
        pilot.act.produce_reward_action({ action = "receive", index = 0 })
        pilot.sleep(500)
        pcall(function() pilot.wait.loading_done(10000) end)
        for _ = 1, 10 do
            local chk = pilot.read.produce_reward()
            if not chk or not chk.active then break end
            local curId = (chk.rewards and chk.rewards[1] and chk.rewards[1].id) or ""
            if curId ~= firstId then break end
            pilot.sleep(300)
        end
        return true, "confirmed skipped reward"
    end

    pilot.log(string.format("[produce.reward] selecting #%d %s (score=%.1f)", bestIdx, bestName, bestScore))
    pilot.act.produce_reward_action({ action = "select", index = bestIdx })
    pilot.sleep(250)

    local after = pilot.read.produce_reward()
    if after and after.active then
        local firstId = (after.rewards and after.rewards[1] and after.rewards[1].id) or ""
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
            if after.receiveEnabled and after.receiveReady ~= false then
                pilot.act.produce_reward_action({ action = "receive", index = bestIdx })
                pilot.sleep(500)
                pcall(function() pilot.wait.loading_done(10000) end)
                -- Wait for this reward offer view to dismiss or change so we never double-submit receive (Error 1001)!
                for _ = 1, 10 do
                    local chk = pilot.read.produce_reward()
                    if not chk or not chk.active then break end
                    local curId = (chk.rewards and chk.rewards[1] and chk.rewards[1].id) or ""
                    if curId ~= firstId then break end
                    pilot.sleep(300)
                end
                return true, "received reward #" .. tostring(bestIdx) .. " " .. bestName
            elseif after.receiveEnabled == false and after.skipVisible and after.skipReady ~= false then
                pilot.log("[produce.reward] receive disabled -> toggling skip & confirming (index=0)")
                pilot.act.produce_reward_action({ action = "skip", index = 0 })
                pilot.sleep(250)
                local afterSkip = pilot.read.produce_reward()
                if afterSkip and afterSkip.active and afterSkip.receiveEnabled and afterSkip.receiveReady ~= false then
                    pilot.act.produce_reward_action({ action = "receive", index = 0 })
                end
                pilot.sleep(500)
                pcall(function() pilot.wait.loading_done(10000) end)
                for _ = 1, 10 do
                    local chk = pilot.read.produce_reward()
                    if not chk or not chk.active then break end
                    local curId = (chk.rewards and chk.rewards[1] and chk.rewards[1].id) or ""
                    if curId ~= firstId then break end
                    pilot.sleep(300)
                end
                return true, "skipped unreceivable reward"
            else
                return false, "reward button not ready"
            end
        end
    end
    return true, "reward selected"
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

            -- Strongly avoid trouble cards or risky low-probability choices
            if badge:find("トラブル") or desc:find("トラブル") then score = score - 60 end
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
    return true, "chose event #" .. tostring(bestIdx)
end

function M.handle_shop(shop, cfg, ps)
    cfg = cfg or {}
    local pp = shop.producePoint or 0
    local items = shop.items or {}
    local bought = 0
    local reservePP = cfg.shopReservePP or 40
    local isDrinkFull = (ps and ps.isDrinkMax == true) and (type(ps.drinks) == "table" and #ps.drinks > 0)
    local minHeldDrink = isDrinkFull and min_held_drink_score(ps, cfg) or nil

    local candidates = {}
    for _, it in ipairs(items) do
        local rt = tostring(it.resourceType or "")
        -- Only auto-buy direct card / drink slots (skip upgrade/delete slots which open card-selector sheets)
        local isDirect = rt:find("ProduceCard") ~= nil or rt:find("ProduceDrink") ~= nil
        if isDirect and not it.purchased and not it.locked then
            local price = it.price or 999999
            local want = false
            local priority = 0
            if price > 0 and price <= (pp - reservePP) then
                if rt:find("Drink") then
                    local normRarity = normalize_rarity(it.rarity)
                    local drinkObj = {
                        id = it.resourceId or "",
                        name = it.name or "",
                        rarity = it.rarity or "",
                        planType = it.planType or "",
                        description = it.description or "",
                    }
                    local itemDrinkScore = M.score_drink(drinkObj, cfg, ps)
                    local priceOk = (normRarity == "Ssr" and price <= 140)
                        or (normRarity == "Sr" and price <= 100)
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
                elseif rt:find("Card") then
                    if it.discount or ((it.upgradeCount or 0) > 0 and price <= 140) then
                        want = true
                        local cardRarity = normalize_rarity(it.rarity)
                        local rarityBonus = ((cfg.rarityScore and cfg.rarityScore[cardRarity]) or (cardRarity == "Legend" and 55) or 10) * 4
                        priority = 160 + rarityBonus + (it.upgradeCount or 0) * 40 + (it.discount and 30 or 0)
                    end
                end
            end
            if want then
                candidates[#candidates + 1] = { item = it, price = price, priority = priority }
            end
        end
    end

    table.sort(candidates, function(a, b)
        if a.priority ~= b.priority then
            return a.priority > b.priority
        end
        return (a.item.index or 0) < (b.item.index or 0)
    end)

    for _, cand in ipairs(candidates) do
        local it = cand.item
        local price = cand.price
        if price <= (pp - reservePP) then
            pilot.log(string.format(
                "[produce.shop] buying #%d (pos=%d) [%s] %s (%d PP)",
                it.index or 0, it.position or 0, tostring(it.rarity or ""), it.name or "?", price
            ))
            local res = pilot.act.produce_shop_buy({ index = it.index or 0 })
            local msg = tostring(res and res.message or "")
            pilot.log("[produce.shop] -> " .. msg)
            if not msg:find("produce shop buy clicked") then
                pilot.sleep(500)
                break
            end
            -- Wait for ScheduleShopConfirmSheetPresenter to open cleanly before confirming
            local confirmed = false
            for _ = 1, 8 do
                pilot.sleep(350)
                local st = pilot.state()
                if st.errorSheetActive then break end
                if st.layersActive and tostring(st.topLayer or ""):find("Confirm") then
                    pilot.sleep(350)
                    local cf = pilot.act.sheet_confirm()
                    pilot.log("[produce.shop] confirm -> " .. tostring(cf and cf.message or ""))
                    confirmed = true
                    break
                end
            end
            if confirmed then
                pilot.sleep(800)
                pcall(function() pilot.wait.loading_done(10000) end)
            end
            -- Clear any acquisition overlay / DrinkMax sheet before exiting shop
            for _ = 1, 8 do
                local st2 = pilot.state()
                if st2.errorSheetActive then break end
                if st2.layersActive and tostring(st2.topLayer or ""):find("ProduceDrinkMax") then
                    M.handle_drink_max(cfg, ps)
                    pilot.sleep(400)
                else
                    local adv = pilot.act.produce_advance()
                    local advMsg = tostring(adv and adv.message or "")
                    if advMsg == "nothing to advance" then break end
                    pilot.sleep(500)
                end
            end
            bought = bought + 1
            pp = pp - price
            if bought >= 1 then break end
        end
    end
    pilot.log(string.format("[produce.shop] exiting shop (bought=%d, remainingPP=%d)", bought, pp))
    pilot.act.produce_shop_exit()
    pilot.sleep(1000)
    local stExit = pilot.state()
    if stExit.layersActive then
        pilot.act.sheet_confirm()
        pilot.sleep(1200)
    end
    pcall(function() pilot.wait.event("state_changed", { timeout_ms = 6000 }) end)
    pcall(function() pilot.wait.loading_done(12000) end)
    return true, "shop handled (bought=" .. tostring(bought) .. ")"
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
    return true, "outing chose " .. tostring(best.type)
end

function M.handle_customize(cards, forceExit)
    local phase = tostring((cards and cards.customizePhase) or "unknown")
    if not forceExit and cards and cards.customizeListReady == false and not cards.overlayOpen
        and (phase == "select_card" or phase == "transition") then
        pilot.log("[produce.customize] customize list not ready yet -> waiting")
        pilot.sleep(450)
        return false, "customize list not ready"
    end
    local remain = (cards and cards.remainingCustomizeCount) or -1
    local affordable = (cards and cards.affordableCardCount) or 0
    local idx = 0
    if forceExit or remain == 0 or (phase == "select_card" and affordable == 0) then
        idx = -1
    end
    pilot.log(string.format("[produce.customize] phase=%s remain=%d affordable=%d idx=%d", phase, remain, affordable, idx))
    local res = pilot.act.produce_customize_choose({ customizeIndex = idx })
    local msg = tostring(res and res.message or "")
    pilot.log("[produce.customize] -> " .. msg)

    if msg:find("no customize") then
        pilot.act.produce_shop_exit()
        pilot.sleep(700)
    elseif msg:find("execute") or msg:find("go_next") or msg:find("GoNextAsync") or msg:find("completed") then
        -- Wait for confirmation sheet (e.g. ProduceReferenceConfirmSheet / exit confirm) or loading
        for _ = 1, 5 do
            pilot.sleep(350)
            local st = pilot.state()
            if st.errorSheetActive then break end
            if st.layersActive and st.topLayer and st.topLayer ~= "(none)" then
                pilot.log("[produce.customize] confirming sheet: " .. tostring(st.topLayer))
                pilot.act.sheet_confirm()
                pilot.sleep(700)
                break
            end
            if st.loading then break end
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
