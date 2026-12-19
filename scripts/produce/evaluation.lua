-- Rating conversions (community measurements): https://sakigames.jp/gakuen-idolmaster/eval-calculator/
-- These are marginal projections: completed exams are constants common to all routes.
local M = {}

-- Upper bound, slope in thousandths, intercept. Use integers at score breakpoints.
local regular = {{5000,300,0},{10000,150,750},{20000,80,1450},{30000,40,2250},
    {40000,20,2850},{200000,10,3250},{math.huge,0,5250}}
local legendMid = {{10000,110,0},{20000,80,300},{30000,50,900},{40000,8,2160},
    {50000,3,2360},{60000,2,2410},{200000,1,2470},{math.huge,0,2670}}
local legendFinal = {{300000,15,0},{500000,10,1500},{600000,8,2500},
    {2000000,1,6700},{math.huge,0,8700}}
local hifRound1 = {{300000,0,0},{700000,10,-3000},{1000000,3,1900},
    {1200000,2,2900},{1400000,1,4100},{math.huge,0,5500}}
local hifRound2 = {{600000,0,-2000},{900000,4,-4400},{1500000,8,-8000},
    {2000000,2,1000},{2400000,1,3000},{math.huge,0,5400}}
local votes = {{20000,100,0},{40000,85,300},{60000,70,900},{80000,65,1200},{100000,60,1600}}
local votesPro = {{math.huge,55,2100}}
local votesMaster = {{120000,50,2600},{140000,40,3800},{math.huge,30,5200}}
local function convert(bands, x)
    for _, band in ipairs(bands) do
        if x <= band[1] then return (x * band[2]) // 1000 + band[3] end
    end
end

-- Interpolate Master parameter breakpoints independently for each attribute.
local function multiplier(rows, key, stat)
    local prev = rows[1]
    if stat <= prev.parameter then return prev[key] end
    for i = 2, #rows do
        local row = rows[i]
        if stat <= row.parameter then
            return prev[key] + (row[key] - prev[key]) * (stat - prev.parameter) / (row.parameter - prev.parameter)
        end
        prev = row
    end
    return prev[key]
end

local function predictor(t)
    if not t or not t.scoreCurve or #t.scoreCurve < 2 or (t.baseScore or 0) <= 0 then return end
    local rows = t.scoreCurve
    local function power(vo, da, vi)
        return t.vocal * multiplier(rows, 'vocal', vo) + t.dance * multiplier(rows, 'dance', da)
            + t.visual * multiplier(rows, 'visual', vi)
    end
    -- BaseScore at the reference spread is a proxy, not a simulation of the deck.
    local ref = power(t.vocal, t.dance, t.visual)
    if ref <= 0 then return end
    return function(vo, da, vi, availability)
        return math.floor(t.baseScore * power(vo, da, vi) / ref * availability)
    end
end

-- Independent uniform rival ranges. Keep the top-three probabilities, not just
-- the rank against mean scores: a single point shouldn't flip an entire award.
local function podium(t, score)
    if not t.rivals or #t.rivals == 0 then return 0, 0, 0, nil end
    local first, second, third, rank = 1, 0, 0, 1
    for _, rival in ipairs(t.rivals) do
        local loss = math.max(0, math.min(1, (rival.max - score) / math.max(1, rival.max - rival.min + 1)))
        local win = 1 - loss
        first, second, third = first * win, second * win + first * loss, third * win + second * loss
        rank = rank + loss
    end
    return first, second, third, rank
end

local function capped(x, limit, bonus)
    return limit > 0 and math.min(limit, x + bonus) or x + bonus
end

-- Build once per planning call. No cross-run state: support/rival data can change.
function M.build(ps, schedule, ctx)
    local id = ps.produceId or schedule.produceId
    local legend = id == 'produce-006'
    local firstStar = legend or id == 'produce-001' or id == 'produce-002' or id == 'produce-003'
    local nia = id == 'produce-004' or id == 'produce-005'
    local hif = id == 'produce-008'
    local qualifier = id == 'produce-007'
    if not (firstStar or nia or hif or qualifier) then return end
    local final = ctx.final or (ctx.next and ctx.next.stepType == 'AuditionFinal' and ctx.next)
    local mid = ctx.next and ctx.next.stepType ~= 'AuditionFinal' and ctx.next or nil
    local finalScore, midScore = predictor(final), predictor(mid)
    if (firstStar or hif) and not finalScore then return end
    local limits = ctx.limits
    local threshold = ctx.dangerStamina
    local coefficient = (hif or qualifier) and 20 or (legend and 21 or 23)
    local function value(vo, da, vi, hp, voteCount, star)
        local stats = ((vo + da + vi) * coefficient) // 10
        if nia then
            local v = voteCount or 0
            return stats + (convert(votes, v) or convert(id == 'produce-005' and votesMaster or votesPro, v))
        elseif qualifier then
            return stats + ((star or 0) * 135) // 10 - 2160
        end
        -- Only the imminent exam uses its projected post-recovery stamina.
        local availability = hp and threshold and threshold > 0 and math.min(1, hp / threshold) or 1
        local score = finalScore(vo, da, vi, mid and 1 or availability)
        local previous = midScore and midScore(vo, da, vi, availability)
        if hif then
            return stats + ((star or 0) * 75) // 10 + convert(hifRound2, score)
                + (previous and convert(hifRound1, previous) or 0), score, nil, previous
        end
        local p1, p2, p3, rank = podium(final, score)
        local function after(bonus)
            return ((capped(vo, limits.Vocal, bonus) + capped(da, limits.Dance, bonus)
                + capped(vi, limits.Visual, bonus)) * coefficient) // 10
        end
        local points = stats + convert(legend and legendFinal or regular, score)
            + p1 * (1700 + after(legend and 160 or 30) - stats)
            + p2 * (900 + after(legend and 80 or 20) - stats)
            + p3 * (500 + after(legend and 40 or 10) - stats)
        if previous then
            local a, b, c, midRank = podium(mid, previous)
            local pass = midRank and (a + b + c) or 1
            local earned = legend and convert(legendMid, previous) or 0
            -- Failed midterms cannot collect the final exam rewards.
            points = pass * (points + earned) + (1 - pass) * (stats + (legend and previous * 220 // 1000 or 0))
        end
        return points, score, rank, previous
    end
    return value, coefficient / 10
end

return M
