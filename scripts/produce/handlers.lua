-- 0-LLM Produce Screen Handlers (Rewards, Events, Shop, Outing, Customize, DrinkMax).

local M = {}

local function score_reward(r, cfg, drinkLimitWarning)
    local score = 0
    local rt = tostring(r.resourceType or "")
    local rarity = tostring(r.cardRarity or "")
    score = score + (cfg.rarityScore[rarity] or 10)
    if r.recommended then score = score + cfg.preferRecommendedBonus end
    if (r.cardUpgradeCount or 0) > 0 then score = score + cfg.preferUpgradeBonus * r.cardUpgradeCount end
    if r.isNew then score = score + cfg.preferNewBonus end
    if (r.addParameter or 0) > 0 then score = score + math.min(25, r.addParameter * 0.4) end

    -- Avoid trouble/negative descriptions
    local desc = tostring(r.description or "")
    if desc:find("トラブル") then score = score - 50 end

    if rt:find("Drink") then
        score = score + cfg.drinkBaseScore
        if drinkLimitWarning then
            score = score - 15
        end
    end
    return score
end

function M.handle_reward(rw, cfg)
    local rewards = rw.rewards or {}
    if #rewards == 0 then
        return false, "empty reward list"
    end

    local bestIdx = 1
    local bestScore = -1e9
    local bestName = ""
    for _, r in ipairs(rewards) do
        local sc = score_reward(r, cfg, rw.drinkLimitWarning)
        if sc > bestScore then
            bestScore = sc
            bestIdx = r.index or 1
            bestName = r.name or r.cardId or r.drinkId or "?"
        end
    end

    -- Only reroll when all offered choices are very weak (e.g. only N / trouble cards)
    if bestScore < 11 and rw.rerollEnabled then
        pilot.log(string.format("[produce.reward] best score %.1f too low -> reroll", bestScore))
        pilot.act.produce_reward_action({ action = "reroll", index = bestIdx })
        pilot.sleep(700)
        return true, "rerolled reward"
    end

    pilot.log(string.format("[produce.reward] selecting #%d %s (score=%.1f)", bestIdx, bestName, bestScore))
    pilot.act.produce_reward_action({ action = "select", index = bestIdx })
    pilot.sleep(250)

    local after = pilot.read.produce_reward()
    if after and after.active then
        if after.receiveEnabled then
            pilot.act.produce_reward_action({ action = "receive", index = bestIdx })
            pilot.sleep(500)
            return true, "received reward #" .. tostring(bestIdx) .. " " .. bestName
        elseif after.skipVisible then
            pilot.act.produce_reward_action({ action = "skip", index = 0 })
            pilot.sleep(500)
            return true, "skipped unreceivable reward"
        end
    end
    return true, "reward selected"
end

function M.has_ready_event_choice(ev)
    if not ev or not ev.active or not ev.choices then return false end
    for _, c in ipairs(ev.choices) do
        if (c.index or 0) >= 1 and c.active ~= false and c.valid ~= false and c.disabled ~= true then
            return true
        end
    end
    return false
end

function M.handle_event(ev, ps)
    local choices = ev.choices or {}
    local stamina = (ps and ps.stamina) or 20
    local maxStamina = math.max(1, (ps and ps.maxStamina) or 30)
    local ratio = stamina / maxStamina

    local bestIdx = nil
    local bestScore = -1e9
    local bestLabel = ""

    for _, c in ipairs(choices) do
        if (c.index or 0) >= 1 and c.active ~= false and c.valid ~= false and c.disabled ~= true then
            local score = 0
            local badge = tostring(c.badge or "")
            local text = tostring(c.text or "")
            local desc = tostring(c.description or "")
            local stDelta = c.stamina or 0
            local ppDelta = c.producePoint or 0

            -- Strongly avoid trouble cards or risky low-probability choices
            if badge:find("トラブル") or desc:find("トラブル") then score = score - 60 end
            if c.alwaysSuccessful == false and (c.successProbabilityPermyriad or 10000) < 7000 then
                score = score - 25
            end

            -- Stamina valuation depends on current stamina ratio
            if stDelta > 0 then
                score = score + stDelta * (ratio < 0.55 and 4.0 or 1.5)
            elseif stDelta < 0 then
                if stamina + stDelta <= 2 then
                    score = score - 80
                else
                    score = score + stDelta * (ratio < 0.45 and 3.0 or 0.8)
                end
            end

            -- PP & card rewards
            score = score + ppDelta * 0.25
            if c.produceCardId and c.produceCardId ~= "" then
                score = score + 18 + (c.produceCardUpgradeCount or 0) * 10
            end
            if text:find("体力") or desc:find("体力回復") then
                score = score + (ratio < 0.6 and 20 or 5)
            end

            if score > bestScore then
                bestScore = score
                bestIdx = c.index or 1
                bestLabel = text ~= "" and text or ("#" .. tostring(bestIdx))
            end
        end
    end

    if not bestIdx then
        return false, "no selectable event choice"
    end

    pilot.log(string.format("[produce.event] choosing #%d %s (score=%.1f)", bestIdx, bestLabel, bestScore))
    pilot.act.produce_event_choose({ index = bestIdx })
    pilot.sleep(700)
    return true, "chose event #" .. tostring(bestIdx)
end

function M.handle_shop(shop, cfg)
    local pp = shop.producePoint or 0
    local items = shop.items or {}
    local bought = 0

    for _, it in ipairs(items) do
        local rt = tostring(it.resourceType or "")
        -- Only auto-buy direct card / drink slots (skip upgrade/delete slots which open card-selector sheets)
        local isDirect = rt:find("ProduceCard") ~= nil or rt:find("ProduceDrink") ~= nil
        if isDirect and not it.purchased and not it.locked then
            local price = it.price or 999999
            local want = false
            if price > 0 and price <= (pp - cfg.shopReservePP) then
                if it.discount then
                    want = true
                elseif rt:find("Drink") and price <= 80 then
                    want = true
                elseif rt:find("Card") and (it.upgradeCount or 0) > 0 and price <= 140 then
                    want = true
                end
            end
            if want then
                pilot.log(string.format("[produce.shop] buying #%d (pos=%d) %s (%d PP)", it.index or 0, it.position or 0, it.name or "?", price))
                local res = pilot.act.produce_shop_buy({ index = it.index or 0 })
                pilot.log("[produce.shop] -> " .. tostring(res and res.message or ""))
                pilot.sleep(700)
                local st = pilot.state()
                if st.layersActive then
                    pilot.act.sheet_confirm()
                    pilot.sleep(1200)
                    pcall(function() pilot.wait.loading_done(10000) end)
                end
                -- Clear any acquisition overlay / DrinkMax sheet before next purchase
                for _ = 1, 3 do
                    local st2 = pilot.state()
                    if st2.layersActive and tostring(st2.topLayer or ""):find("ProduceDrinkMax") then
                        pilot.act.produce_drink_max_discard({ index = 0 })
                        pilot.sleep(800)
                    else
                        local adv = pilot.act.produce_advance()
                        if tostring(adv and adv.message or "") == "nothing to advance" then break end
                        pilot.sleep(500)
                    end
                end
                bought = bought + 1
                pp = pp - price
                if bought >= 1 then break end
            end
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
    pilot.act.produce_outing_choose({ businessType = best.type, index = best.index or 1 })
    pilot.sleep(900)
    return true, "outing chose " .. tostring(best.type)
end

function M.handle_customize(cards)
    pilot.log("[produce.customize] executing customize or exiting")
    local res = pilot.act.produce_customize_choose({ customizeIndex = 0 })
    pilot.sleep(700)
    if res and tostring(res.message or ""):find("no customize") then
        pilot.act.produce_shop_exit()
    else
        pilot.act.sheet_confirm()
    end
    pilot.sleep(600)
    return true, "customize handled"
end

return M
