---@meta
--- EmmyLua type definitions for `gakumas-pilot` Lua 5.4 runtime (`require("pilot")`).

---@class GameSnapshot
---@field source string
---@field userId? string
---@field userName? string
---@field screen? string
---@field screenState? string
---@field topLayer? string
---@field layersActive? boolean
---@field loading? boolean
---@field errorSheetActive? boolean
---@field advActive? boolean
---@field maintenance? string
---@field masterHash? string
---@field frameCount? integer
---@field tsMs integer

---@class PilotNav
---@field goto_screen fun(screen: string): table
---@field go_home fun(): table

---@class PilotWait
---@field event fun(kind: string, opts?: { screen?: string, timeout_ms?: integer }): GameSnapshot
---@field screen fun(name: string, timeout_ms?: integer): GameSnapshot
---@field loading_done fun(timeout_ms?: integer): GameSnapshot

---@class PilotRead
---@field account fun(): table
---@field item_list fun(): table
---@field daily_state fun(): table
---@field shop_list fun(): table
---@field exchange_list fun(): table
---@field exchange_items fun(): table
---@field mission_list fun(params?: { category?: string }): table
---@field gift_list fun(): table
---@field pvp_state fun(): table
---@field club_state fun(): table
---@field capsule_state fun(): table
---@field support_list fun(): table
---@field layout fun(params?: { includeInactive?: boolean }): table
---@field find fun(params: { pattern: string }): table
---@field produce_state fun(): table
---@field produce_schedule fun(): table
---@field exam_state fun(): table
---@field exam_hand fun(): table

---@class PilotAct
---@field click_path fun(params: { path: string }): table
---@field tap_path fun(params: { path: string }): table
---@field invoke_callback fun(params: { path: string }): table
---@field tap_at fun(params: { x: number, y: number }): table
---@field sheet_confirm fun(): table
---@field sheet_close fun(): table
---@field loading_hide fun(): table
---@field adv fun(params: { op: string, value?: boolean }): table
---@field daily_collect_money fun(): table
---@field work_select fun(params: { work: string }): table
---@field work_start fun(params?: { durationIndex?: integer }): table
---@field gift_receive fun(params?: { giftId?: string }): table
---@field mission_receive fun(): table
---@field shop_enter fun(params?: { target?: string }): table
---@field shop_buy_item fun(params: { itemId?: string, name?: string, freeOnly?: boolean, price?: integer }): table
---@field exchange_enter fun(params: { type: string, exchangeId?: string }): table
---@field exchange_buy fun(params: { itemId?: string, name?: string, type?: string }): table
---@field exchange_reset fun(): table
---@field pvp_enter fun(): table
---@field pvp_auto_set fun(): table
---@field pvp_challenge fun(params: { rival: string }): table
---@field club_enter fun(): table
---@field club_receive fun(): table
---@field club_request fun(): table
---@field club_donate fun(): table
---@field capsule_enter fun(): table
---@field capsule_draw fun(params: { kind: string }): table
---@field support_enter fun(): table
---@field support_upgrade fun(): table

---@class PilotSolver
---@field solve_exam fun(req: { mode?: string, budgetMs?: integer, threads?: integer, openingJson?: table, obs?: table, loadout?: table }): table

---@class PilotTime
---@field now_local fun(): { hour: integer, minute: integer, second: integer, timestampMs: integer }

---@class PilotApi
---@field log fun(...: any)
---@field warn fun(...: any)
---@field sleep fun(ms: integer)
---@field state fun(): GameSnapshot
---@field call fun(method: string, params?: table, opts?: { timeout_ms?: integer, confirm_danger?: boolean }): any
---@field recover fun(): boolean
---@field handoff fun(kind: string, reason: string)
---@field nav PilotNav
---@field wait PilotWait
---@field read PilotRead
---@field act PilotAct
---@field solver PilotSolver
---@field time PilotTime

---@type PilotApi
pilot = {}
return pilot
