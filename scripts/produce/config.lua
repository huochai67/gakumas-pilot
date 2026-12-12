-- 0-LLM Produce & Exam strategy configuration.
-- Edit freely in the GUI Lua editor; changes take effect immediately on next run.

local pilot = require("pilot")

local M = {}

M.namespace = "produce.run"

M.schema = {
    {
        key = "scenario",
        label = "目标培育剧本",
        type = "select",
        section = "开局配置",
        description = "选择 auto 将自动根据当前进行中的培育识别初 / N.I.A / H.I.F 预设参数；若已选择具体剧本 ID 将自动同步。",
        default = "auto",
        options = {
            { value = "auto", label = "自动识别" },
            { value = "hajime", label = "初 (Hajime)" },
            { value = "nia", label = "N.I.A" },
            { value = "hif", label = "H.I.F" },
        },
    },
    {
        key = "produceGroupId",
        label = "目标剧本组 ID",
        type = "string",
        section = "开局配置",
        description = "连接游戏后建议在「培育 & 考试」页面直接点选剧本组与难度；留空时按目标培育剧本自动匹配。",
        placeholder = "留空则自动匹配…",
        default = "",
    },
    {
        key = "produceId",
        label = "目标难度 / 剧本 ID",
        type = "string",
        section = "开局配置",
        description = "指定具体难度（如 レギュラー / プロ / マスター / レジェンド）对应的 ProduceId；留空时自动选择该剧本组最高已解锁难度。",
        placeholder = "留空则自动选择最高已解锁难度…",
        default = "",
    },
    {
        key = "targetCharacterId",
        label = "目标培育角色",
        type = "select",
        section = "开局配置",
        description = "开新局时自动选中的角色；若未指定下方 P 偶像卡 ID，将自动选择该角色稀有度与特训等级最高的卡。",
        default = "",
        options = {
            { value = "", label = "不指定（沿用游戏默认）" },
            { value = "hski", label = "花海 咲季 (hski)" },
            { value = "ttmr", label = "月村 手毬 (ttmr)" },
            { value = "fktn", label = "藤田 ことね (fktn)" },
            { value = "amao", label = "有村 麻央 (amao)" },
            { value = "kllj", label = "葛城 リーリヤ (kllj)" },
            { value = "kcna", label = "倉本 千奈 (kcna)" },
            { value = "ssmk", label = "紫雲 清夏 (ssmk)" },
            { value = "shro", label = "篠澤 広 (shro)" },
            { value = "hrnm", label = "姫崎 莉波 (hrnm)" },
            { value = "hume", label = "花海 佑芽 (hume)" },
            { value = "jsna", label = "十王 星南 (jsna)" },
            { value = "hmsz", label = "秦谷 美鈴 (hmsz)" },
            { value = "atbm", label = "雨夜 燕 (atbm)" },
            { value = "hkne", label = "氷渡 香名江 (hkne)" },
        },
    },
    {
        key = "targetIdolCardId",
        label = "目标 P 偶像卡 ID",
        type = "string",
        section = "开局配置",
        description = "连接游戏后建议在「培育 & 考试」页面直接点选已有 P 偶像卡；留空时自动选择该角色最强卡。",
        placeholder = "留空则按角色自动选择最强卡…",
        default = "",
    },
    {
        key = "solverMode",
        label = "考试求解器后端",
        type = "select",
        section = "考试求解器",
        description = "open-gnrpa 直接读取全知牌库与随机态，开局一次性求解并 0ms 回放；seedlock-fast 为盲扫种子锁。",
        default = "open-gnrpa",
        options = {
            { value = "open-gnrpa", label = "Open-GNRPA (推荐)" },
            { value = "seedlock-fast", label = "Seedlock Fast" },
            { value = "ismcts", label = "ISMCTS" },
        },
    },
    {
        key = "solverBudgetMs",
        label = "求解时间预算 (ms)",
        type = "integer",
        section = "考试求解器",
        description = "12 回合 N.I.A / H.I.F 建议 1200-1500ms 以解锁 Level 3 GNRPA。",
        default = 350,
        min = 50,
        max = 30000,
        step = 50,
    },
    {
        key = "lessonUseDrinks",
        label = "课程允许使用饮料",
        type = "boolean",
        section = "考试求解器",
        description = "关闭时不向求解器传入饮料，课程纯靠手牌达成上限分并最大化剩余体力。",
        default = false,
    },
    {
        key = "midtermTargetScore",
        label = "期中目标分 (0=冲最高分)",
        type = "integer",
        section = "考试求解器",
        description = "设为 >0 时启用规定分最小体力消耗搜索，达标后优先保留体力；设为 0 则冲最高分。",
        default = 0,
        min = 0,
        max = 100000,
        step = 100,
    },
    {
        key = "midtermUseDrinks",
        label = "期中允许使用饮料",
        type = "boolean",
        section = "考试求解器",
        description = "关闭时期中不传饮料，纯靠手牌达标或冲分，保留饮料到期末。",
        default = false,
    },
    {
        key = "finalTargetScore",
        label = "期末目标分 (0=冲最高分)",
        type = "integer",
        section = "考试求解器",
        description = "设为 >0 时达标即转为保体力模式；默认 0 冲极限高分。",
        default = 0,
        min = 0,
        max = 200000,
        step = 500,
    },
    {
        key = "skipUnreadStory",
        label = "自动跳过未读培育剧情",
        type = "boolean",
        section = "培育流程",
        default = true,
    },
    {
        key = "maxProduceTicks",
        label = "单局最大步进循环上限",
        type = "integer",
        section = "培育流程",
        default = 600,
        min = 100,
        max = 2000,
        step = 50,
    },
    {
        key = "avoidLessonBelowStamina",
        label = "避开课程的低体力警戒线",
        type = "integer",
        section = "体力与经济策略",
        description = "低于该体力值时 DP 会大幅惩罚排课与高消耗授業，优先外出或休息。",
        default = 6,
        min = 0,
        max = 20,
        step = 1,
    },
    {
        key = "refreshPenalty",
        label = "主动休息 (Refresh) 惩罚权重",
        type = "integer",
        section = "体力与经济策略",
        description = "越高越倾向于全程不休息（0 休）；调低则允许在体力吃紧时更早安排休息。",
        default = 12,
        min = 0,
        max = 60,
        step = 1,
    },
    {
        key = "shopMinPP",
        label = "进培育商店最低 P 点数",
        type = "integer",
        section = "体力与经济策略",
        default = 150,
        min = 0,
        max = 600,
        step = 10,
    },
    {
        key = "shopReservePP",
        label = "培育商店保留 P 点数",
        type = "integer",
        section = "体力与经济策略",
        default = 40,
        min = 0,
        max = 300,
        step = 10,
    },
    {
        key = "customizeMinPP",
        label = "强化/自定义最低 P 点数",
        type = "integer",
        section = "体力与经济策略",
        default = 100,
        min = 0,
        max = 400,
        step = 10,
    },
    {
        key = "spLessonBonus",
        label = "SP 课程优先加权分",
        type = "integer",
        section = "体力与经济策略",
        default = 45,
        min = 0,
        max = 200,
        step = 5,
    },
    {
        key = "dpHorizonDays",
        label = "体力 DP 规划前瞻天数",
        type = "integer",
        section = "体力与经济策略",
        description = "向后规划的最大日程天数（遇到考试/试镜日会自动截至该考试日）。",
        default = 10,
        min = 1,
        max = 20,
        step = 1,
    },
    {
        key = "dpBeamWidth",
        label = "日程 DP 每层保留路线数",
        type = "integer",
        section = "体力与经济策略",
        description = "每个首日候选独立保留不同体力和属性分配的路线。越大越精细，但耗时越高。",
        default = 64,
        min = 4,
        max = 256,
        step = 4,
    },
    {
        key = "lessonStaminaCost",
        label = "普通课程预计体力消耗",
        type = "integer",
        section = "体力与经济策略",
        default = 6,
        min = 0,
        max = 20,
        step = 1,
    },
    {
        key = "spLessonStaminaCost",
        label = "SP 课程预计体力消耗",
        type = "integer",
        section = "体力与经济策略",
        default = 8,
        min = 0,
        max = 20,
        step = 1,
    },
    {
        key = "selfLessonStaminaCost",
        label = "自主训练(普通)体力消耗",
        type = "integer",
        section = "体力与经济策略",
        default = 6,
        min = 0,
        max = 25,
        step = 1,
    },
    {
        key = "eventSchoolStaminaCost",
        label = "授業/事件预计体力消耗",
        type = "integer",
        section = "体力与经济策略",
        description = "来自 ProduceStepEventSuggestion（通常 4/5/8，含 0 耗保底项）；用于 DP 扣体预测。",
        default = 5,
        min = 0,
        max = 20,
        step = 1,
    },
    {
        key = "outingRecoveryPermil",
        label = "外出(おでかけ)预计回体千分比",
        type = "integer",
        section = "体力与经济策略",
        description = "来自 Activity 事件表（50~100 PP 项通常回 40%~60%，0 PP 项回 20%~30%）；400 = 40% 最大体力。",
        default = 400,
        min = 0,
        max = 1000,
        step = 50,
    },
    {
        key = "preExamAutoRecoveryPermil",
        label = "考前自动回体比例 (千分比)",
        type = "integer",
        section = "体力与经济策略",
        description = "考试/试镜前系统自动恢复的体力比例（500 = 50%），DP 据此优先规划全程不休息。",
        default = 500,
        min = 0,
        max = 1000,
        step = 50,
    },
}

M.defaults = {
    -- New-run setup selection
    produceGroupId = "",
    produceId = "",
    targetCharacterId = "",
    targetIdolCardId = "",

    -- Exam solver backend:
    --   "open-gnrpa" (default, direct live-memory full-info board via exact randomState + deck, zero seed scan)
    --   "seedlock-fast" (Zero-NN blind seed-locking on Auditions + auto open-gnrpa on Lessons)
    --   "ismcts"
    solverMode = "open-gnrpa",
    solverBudgetMs = 350,
    lessonUseDrinks = false,
    midtermTargetScore = 0,
    midtermUseDrinks = false,
    finalTargetScore = 0,
    maxExamActions = 160,
    maxProduceTicks = 600,
    skipUnreadStory = true,

    -- Stamina management thresholds & zero-refresh DP parameters
    avoidLessonBelowStamina = 6,
    preExamAutoRecoveryPermil = 500,
    refreshPenalty = 12,
    dpHorizonDays = 10,
    dpBeamWidth = 64,
    lessonStaminaCost = 6,
    spLessonStaminaCost = 8,
    selfLessonStaminaCost = 6,
    spSelfLessonStaminaCost = 8,
    eventSchoolStaminaCost = 5,
    outingRecoveryPermil = 400,
    outingFreeRecoveryPermil = 250,
    outingStaminaGain = 0,
    presentStaminaGain = 0,
    -- Economy & shop thresholds
    shopMinPP = 150,
    shopReservePP = 40,
    customizeMinPP = 100,

    -- Prefer SP lessons strongly over normal lessons
    spLessonBonus = 45,
    growthRateWeight = 0.04,

    -- Reward scoring weights (0-LLM heuristic)
    rarityScore = {
        Legend = 55,
        Ssr = 40,
        Sr = 24,
        R = 12,
        N = 4,
    },
    preferRecommendedBonus = 18,
    preferUpgradeBonus = 12,
    preferNewBonus = 5,
    drinkBaseScore = 22,
    drinkRarityScore = {
        Ssr = 400,
        Sr = 260,
        R = 130,
        N = 40,
    },
}

M.scenarios = {
    hajime = {
        shopMinPP = 140,
    },
    nia = {
        shopMinPP = 160,
    },
    hif = {
        shopMinPP = 180,
    },
}

function M.resolve(args, produceState)
    local cfg = {}
    for k, v in pairs(M.defaults) do cfg[k] = v end

    local saved = nil
    if pilot and pilot.config and pilot.config.read then
        local ok, s = pcall(pilot.config.read, M.namespace)
        if ok and type(s) == "table" then
            saved = s
        end
    end

    local scen = "hajime"
    local raw_scen = (args and args.setupScenario) or (args and args.scenario) or (saved and saved.scenario)
    local setup_scen = "auto"
    if raw_scen ~= nil and tostring(raw_scen) ~= "" then
        setup_scen = string.lower(tostring(raw_scen))
    end
    local explicit_scen = (args and args.scenario) or (saved and saved.scenario)
    if explicit_scen and explicit_scen ~= "" and explicit_scen ~= "auto" then
        scen = string.lower(tostring(explicit_scen))
    elseif produceState and produceState.produceName then
        local nm = string.lower(produceState.produceName)
        if nm:find("n.i.a") or nm:find("nia") then
            scen = "nia"
        elseif nm:find("h.i.f") or nm:find("hif") then
            scen = "hif"
        end
    end

    local preset = M.scenarios[scen]
    if preset then
        for k, v in pairs(preset) do cfg[k] = v end
    end

    -- Overlay persisted user overrides from config/produce.run.json (if present)
    if saved then
        for k, v in pairs(saved) do
            if k ~= "scenario" and cfg[k] ~= nil then cfg[k] = v end
        end
    end

    if args then
        for k, v in pairs(args) do
            if cfg[k] ~= nil then cfg[k] = v end
        end
    end
    cfg.scenario = scen
    cfg.setupScenario = setup_scen
    return cfg
end

return M
