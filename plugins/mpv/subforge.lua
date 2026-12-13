-- SubForge Watch-and-Translate Plugin for mpv
--
-- Installation:
--   Copy this file to your mpv scripts directory:
--     Windows: %APPDATA%\mpv\scripts\subforge.lua
--     macOS/Linux: ~/.config/mpv/scripts/subforge.lua
--
-- Keybindings:
--   Ctrl+t  Toggle SubForge live watch-and-translate
--   Alt+t   Force reprioritize translation from current playhead

local mp = require("mp")
local utils = require("mp.utils")
local options = require("mp.options")

local opts = {
    server_url = "http://127.0.0.1:47823",
    target_lang = "zh",
    poll_interval_sec = 2.0,
    auto_enable = false,
    osd_duration_sec = 2.5,
}
options.read_options(opts, "subforge")

local state = {
    enabled = opts.auto_enable,
    active_job_id = nil,
    active_media_id = nil,
    subtitle_path = nil,
    subtitle_added = false,
    last_ready_segments = 0,
    in_flight = false,
    last_media_path = nil,
}

local function osd(msg)
    mp.osd_message("[SubForge] " .. msg, opts.osd_duration_sec)
end

local function is_remote_url(path)
    if not path then
        return true
    end
    return path:match("^https?://") ~= nil
        or path:match("^rtsp://") ~= nil
        or path:match("^rtmp://") ~= nil
end

local function get_current_media_path()
    local path = mp.get_property("path")
    if not path or path == "" then
        return nil
    end
    if is_remote_url(path) then
        return path
    end
    local working_dir = mp.get_property("working-directory") or ""
    if working_dir ~= "" and not path:match("^%a:[/\\]") and not path:match("^/") then
        return utils.join_path(working_dir, path)
    end
    return path
end

local function post_json_async(endpoint, payload_table, callback)
    local body, err = utils.format_json(payload_table)
    if not body then
        mp.msg.warn("SubForge failed to encode JSON: " .. tostring(err))
        if callback then
            callback(nil, err)
        end
        return
    end

    local url = opts.server_url .. endpoint
    mp.command_native_async({
        name = "subprocess",
        playback_only = false,
        capture_stdout = true,
        capture_stderr = true,
        args = {
            "curl",
            "-sS",
            "--max-time",
            "5",
            "-X",
            "POST",
            "-H",
            "Content-Type: application/json",
            "-d",
            body,
            url,
        },
    }, function(success, res, cmd_err)
        if not success or not res or res.status ~= 0 then
            local reason = cmd_err or (res and res.stderr) or "connection failed"
            if callback then
                callback(nil, reason)
            end
            return
        end
        local parsed, parse_err = utils.parse_json(res.stdout or "")
        if not parsed then
            if callback then
                callback(nil, parse_err or "invalid json")
            end
            return
        end
        if callback then
            callback(parsed, nil)
        end
    end)
end

local function ensure_or_reload_subtitle(sub_path, ready_segments)
    if not sub_path or sub_path == "" then
        return
    end
    local info = utils.file_info(sub_path)
    if not info or info.size == 0 then
        return
    end

    if not state.subtitle_added or state.subtitle_path ~= sub_path then
        state.subtitle_path = sub_path
        state.subtitle_added = true
        state.last_ready_segments = ready_segments or 0
        mp.commandv("sub-add", sub_path, "select")
        osd(string.format("Loaded live subtitles (%d lines)", state.last_ready_segments))
    elseif (ready_segments or 0) > state.last_ready_segments then
        state.last_ready_segments = ready_segments
        mp.commandv("sub-reload")
        mp.msg.info(string.format("SubForge reloaded subtitles (%d lines ready)", ready_segments))
    end
end

local function sync_playhead(auto_start, announce)
    if not state.enabled or state.in_flight then
        return
    end

    local media_path = get_current_media_path()
    if not media_path then
        return
    end

    local pos_sec = mp.get_property_number("time-pos", 0) or 0
    local pos_ms = math.max(0, math.floor(pos_sec * 1000))

    state.in_flight = true
    local payload = {
        media_id = state.active_media_id,
        media_path = media_path,
        position_ms = pos_ms,
        target_lang = opts.target_lang,
        auto_start = auto_start == true,
    }

    post_json_async("/api/watch/playhead", payload, function(resp, err)
        state.in_flight = false
        if err or not resp then
            if announce then
                osd("Engine offline at " .. opts.server_url)
            end
            mp.msg.debug("SubForge playhead sync error: " .. tostring(err))
            return
        end

        if resp.job_id then
            state.active_job_id = resp.job_id
        end
        if resp.media_id then
            state.active_media_id = resp.media_id
        end

        local ready = tonumber(resp.ready_segments) or 0
        if resp.subtitle_path then
            ensure_or_reload_subtitle(resp.subtitle_path, ready)
        end

        if announce then
            osd(string.format(
                "Live translate active (%s · %d lines ready)",
                tostring(resp.status or "running"),
                ready
            ))
        end
    end)
end

local poll_timer = nil

local function start_polling()
    if poll_timer then
        poll_timer:resume()
        return
    end
    poll_timer = mp.add_periodic_timer(opts.poll_interval_sec, function()
        sync_playhead(false, false)
    end)
end

local function stop_polling()
    if poll_timer then
        poll_timer:stop()
    end
end

local function reset_media_state()
    state.active_job_id = nil
    state.active_media_id = nil
    state.subtitle_path = nil
    state.subtitle_added = false
    state.last_ready_segments = 0
    state.in_flight = false
end

local function toggle_live_translate()
    state.enabled = not state.enabled
    if state.enabled then
        osd("Live translate ON -> " .. opts.target_lang)
        start_polling()
        sync_playhead(true, true)
    else
        stop_polling()
        osd("Live translate OFF")
    end
end

local function prioritize_here()
    if not state.enabled then
        state.enabled = true
        start_polling()
    end
    osd("Reprioritizing from current playhead...")
    sync_playhead(true, true)
end

mp.register_event("file-loaded", function()
    local media_path = get_current_media_path()
    if media_path ~= state.last_media_path then
        reset_media_state()
        state.last_media_path = media_path
    end
    if state.enabled then
        start_polling()
        sync_playhead(true, true)
    end
end)

mp.register_event("seek", function()
    if state.enabled then
        sync_playhead(false, false)
    end
end)

mp.register_event("end-file", function()
    stop_polling()
    reset_media_state()
end)

mp.add_key_binding("Ctrl+t", "subforge-toggle", toggle_live_translate)
mp.add_key_binding("Alt+t", "subforge-prioritize", prioritize_here)

mp.msg.info("SubForge mpv plugin loaded (Ctrl+T to toggle live translate)")
