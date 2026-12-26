-- Dukkan Shared Locale Helper (`scripts/lib/dukkan_locale.luau`)
-- Pure-Luau locale helper loadable via `local Locale = require("dukkan_locale")`.
-- Resolves language once at require-time (zero per-frame disk I/O).
-- Fails open to `"en"` when running in a sandboxed environment without `io`/`os`.

local function trim(s: string): string
    return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

local function read_state_file(path: string): string?
    if type(io) ~= "table" and type(io) ~= "userdata" then
        return nil
    end
    local open_fn = io.open
    if type(open_fn) ~= "function" then
        return nil
    end
    local ok, file = pcall(open_fn, path, "r")
    if not ok or not file then
        return nil
    end
    local read_ok, data = pcall(function()
        return file:read("*a")
    end)
    pcall(function()
        file:close()
    end)
    if not read_ok or type(data) ~= "string" then
        return nil
    end
    local cleaned = trim(data)
    if cleaned == "" then
        return nil
    end
    return cleaned
end

local function read_env_lang(): string?
    if type(os) ~= "table" and type(os) ~= "userdata" then
        return nil
    end
    local getenv_fn = os.getenv
    if type(getenv_fn) ~= "function" then
        return nil
    end
    local ok, val = pcall(getenv_fn, "LARP_LANGUAGE")
    if not ok or type(val) ~= "string" then
        return nil
    end
    local cleaned = trim(val)
    if cleaned == "" then
        return nil
    end
    return cleaned
end

local function normalize_mode(raw: string?): string
    if type(raw) ~= "string" then
        return "off"
    end
    local lower = string.lower(trim(raw))
    if lower == "full" or lower == "ar" or lower == "ar-sa" or lower == "ar_sa" or lower == "arabic" then
        return "full"
    end
    if lower == "subtitles" or lower == "subs" then
        return "subtitles"
    end
    return "off"
end

local function normalize_lang_override(raw: string?): string?
    if type(raw) ~= "string" then
        return nil
    end
    local lower = string.lower(trim(raw))
    if lower == "" then
        return nil
    end
    if lower == "ar" or lower == "ar-sa" or lower == "ar_sa" or lower == "arabic" or lower == "full" then
        return "ar"
    end
    return "en"
end

local function resolve_initial_mode(): string
    local from_file = read_state_file("mods/dukkan-locale.txt")
        or read_state_file("dukkan-locale.txt")
    if from_file ~= nil then
        return normalize_mode(from_file)
    end
    local from_env = read_env_lang()
    if from_env ~= nil then
        return normalize_mode(from_env)
    end
    return "off"
end

local _mode = resolve_initial_mode()
local _base_lang = if _mode == "full" then "ar" else "en"
local _override: string? = nil

local DukkanLocale = {
    mode = _mode,
    arabic = _base_lang == "ar",
}

function DukkanLocale.lang(): string
    if _override ~= nil then
        return _override
    end
    return _base_lang
end

function DukkanLocale.is_arabic(): boolean
    return DukkanLocale.lang() == "ar"
end

function DukkanLocale.t(en: string, ar: string?): string
    if DukkanLocale.is_arabic() and type(ar) == "string" and ar ~= "" then
        return ar
    end
    return en
end

function DukkanLocale.pick(map: { [string]: any }): any
    if type(map) ~= "table" then
        return nil
    end
    local active = DukkanLocale.lang()
    if map[active] ~= nil then
        return map[active]
    end
    if map["en"] ~= nil then
        return map["en"]
    end
    return nil
end

function DukkanLocale.set_override(new_lang: string?)
    _override = normalize_lang_override(new_lang)
    DukkanLocale.arabic = DukkanLocale.is_arabic()
end

return DukkanLocale
