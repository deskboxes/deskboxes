#pragma once
#include <windows.h>
#include <exception>
#include <string>
#include <winrt/base.h>

namespace dbx
{
    // Rolling-free simple log: %LOCALAPPDATA%\Deskboxes\logs\shellhost.log (+ OutputDebugString).
    void LogInit(const wchar_t* fileOverride = nullptr);
    void Log(const wchar_t* fmt, ...);
    double NowMs(); // monotonic ms since process start

    // Run `f`. What it throws is logged, not thrown on (into WinUI or a window procedure, which
    // ends the process for it): handlers of timers, queued work and events.
    template <class Fn>
    bool Guarded(const wchar_t* what, Fn&& f) noexcept
    {
        try { f(); return true; }
        catch (winrt::hresult_error const& e) { Log(L"%s failed: 0x%08X %s", what, (unsigned)e.code().value, e.message().c_str()); }
        catch (std::exception const& e) { Log(L"%s failed: %S", what, e.what()); }
        return false;
    }

    // A crash is logged (with a small dump next to the log) and ends the process, never with a
    // dialog. Call at start; the second once WinUI is loaded.
    void WatchCrashes();
    void WatchFailFast();
    // For the log when something goes wrong: the exceptions this thread threw lately and where
    // (module+offset, for symbols), and a dump of the process (the last three are kept).
    void LogThrown();
    void WriteDump(EXCEPTION_POINTERS* ep);
    std::wstring Utf8ToWide(const std::string& s);
    std::string WideToUtf8(const std::wstring& s);
    // Give the memory touched by a menu or window back to Windows once it has been closed for a
    // few seconds (the next menu takes back what it needs; it opened in ~20 ms after a trim).
    // Call on the UI thread.
    void TrimMemorySoon();
}
