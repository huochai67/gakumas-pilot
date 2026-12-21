-- 0-LLM Produce & Exam strategy configuration.
-- Changes take effect on the next run.

local M = {}

M.namespace = "produce.run"

M.schema = {
    {
        key = "recordDeckDecisions",
        label = "记录培育轨迹和牌组决策",
        type = "boolean",
        section = "记录",
        description = "在 runs 下保存每日属性、选项、牌组、考试和结算。求解器偏差诊断独立记录。",
        default = true,
    },
    {
        key = "produceGroupId",
        label = "目标剧本组 ID",
        type = "string",
        section = "开局配置",
        description = "在「培育 & 考试」的开局配置中选择剧本组与难度；两者留空时跟随游戏当前剧本。",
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
        options = require("lib.characters")("", "不指定（沿用游戏默认）"),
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
        key = "autoSelectSupportCards",
        label = "自动选择支援卡",
        type = "boolean",
        section = "开局配置",
        description = "用游戏推荐编成替换当前支援卡。两项全开时，培育闭环将直接消耗 AP 开局。",
        default = false,
    },
    {
        key = "autoSelectMemoryCards",
        label = "自动选择回忆卡",
        type = "boolean",
        section = "开局配置",
        description = "自动编成回忆卡（优先使用本地求解器择优，不可用时回退游戏推荐），不租借回忆卡。两项全开时，培育闭环将直接消耗 AP 开局。",
        default = false,
    },
    {
        key = "useMemorySolver",
        label = "回忆卡使用求解器择优",
        type = "boolean",
        section = "开局配置",
        description = "开启「自动选择回忆卡」时，读取自有回忆卡库存并通过 engine-deck 对比游戏推荐编成选出最优回忆卡（普通剧本 4 张 / H.I.F 本战 1 张预选回忆）；关闭或不可用时自动回退游戏默认。",
        default = true,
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
        key = "hifRound1ConserveDrinks",
        label = "H.I.F 本战一轮留饮策略",
        type = "boolean",
        section = "考试求解器",
        description = "开启时，即使允许期中使用饮料，H.I.F 本战第 1 轮在达安全分或剩余饮料不足 3 瓶时也会保留饮料至第 2 轮。",
        default = true,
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
        label = "课程与考试体力警戒线",
        type = "integer",
        section = "体力与经济策略",
        description = "低于该值时优先外出或休息。考前按自动回复后的体力判断，低于警戒线时下调考试估分。设为 0 可关闭警戒线。",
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
        description = "优先使用游戏返回的体力费用。仅在普通课程没有固定费用时采用此设置。",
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
        description = "优先使用游戏返回的体力费用。仅在 SP 课程没有固定费用时采用此设置。",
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
    selectionMemoryId = "",
    autoSelectSupportCards = false,
    autoSelectMemoryCards = false,
    useMemorySolver = true,

    solverBudgetMs = 350,
    lessonUseDrinks = false,
    midtermTargetScore = 0,
    midtermUseDrinks = false,
    hifRound1ConserveDrinks = true,
    finalTargetScore = 0,
    maxExamActions = 160,
    maxProduceTicks = 600,
    skipUnreadStory = true,

    -- Stamina management thresholds & zero-refresh DP parameters
    refreshPenalty = 12,
    dpHorizonDays = 10,
    dpBeamWidth = 64,
    outingRecoveryPermil = 400,
    outingFreeRecoveryPermil = 250,
    outingStaminaGain = 0,
    presentStaminaGain = 0,
    -- Economy & shop thresholds
    shopMinPP = 150,
    shopReservePP = 40,
    maxShopRefreshes = 4,
    customizeMinPP = 100,

    -- Prefer SP lessons strongly over normal lessons
    spLessonBonus = 45,
    growthRateWeight = 0.04,

    -- Mean chooses which skill card to take, independently of local steps.jsonl recording.
    useDeckSolver = true,
    recordDeckDecisions = true,

    -- Reroll gate and rewards outside the skill-card solver.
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
        Ssr = 135,
        Sr = 115,
        R = 75,
        N = 35,
    },
}

-- Share stamina defaults between the configuration form and offline planning.
for _, field in ipairs(M.schema) do
    if field.key:match("StaminaCost$") or field.key == "avoidLessonBelowStamina"
        or field.key == "preExamAutoRecoveryPermil" then
        M.defaults[field.key] = field.default
    end
end
M.defaults.spSelfLessonStaminaCost = M.defaults.spLessonStaminaCost

-- An explicit saved snapshot lets callers reproduce decisions without reading disk.
function M.resolve(args, produceState, saved)
    local cfg = {}
    for k, v in pairs(M.defaults) do cfg[k] = v end

    local pilot = saved == nil and require("pilot")
    if pilot and pilot.config and pilot.config.read then
        local ok, s = pcall(pilot.config.read, M.namespace)
        if ok and type(s) == "table" then
            saved = s
        end
    end

    -- Opening selections never override the strategy of a running produce.
    local name = string.lower(produceState and produceState.produceName or "")
    if name:find("n%.i%.a") or name:find("nia") then
        cfg.shopMinPP = 160
    elseif name:find("h%.i%.f") or name:find("hif") then
        cfg.shopMinPP = 180
    else
        cfg.shopMinPP = 140
    end

    -- Overlay persisted user overrides from config/produce.run.json (if present)
    if saved then
        for k, v in pairs(saved) do
            if cfg[k] ~= nil then cfg[k] = v end
        end
    end

    if args then
        for k, v in pairs(args) do
            if cfg[k] ~= nil then cfg[k] = v end
        end
    end
    return cfg
end

return M
