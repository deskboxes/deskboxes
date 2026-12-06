#include "pch.h"
#include "Log.h"
#include <cstdarg>
#include <dbghelp.h>
#include <share.h>
#include <psapi.h>

namespace dbx
{
    static std::mutex g_logLock;
    static FILE* g_log = nullptr;
    static LARGE_INTEGER g_freq{}, g_t0{};
    static std::wstring g_logDir;

    void LogInit(const wchar_t* fileOverride)
    {
        QueryPerformanceFrequency(&g_freq);
        QueryPerformanceCounter(&g_t0);
        std::wstring path;
        if (fileOverride && *fileOverride) path = fileOverride;
        else
        {
            wchar_t buf[MAX_PATH]{};
            if (GetEnvironmentVariableW(L"LOCALAPPDATA", buf, MAX_PATH))
            {
                path = std::wstring(buf) + L"\\Deskboxes";
                CreateDirectoryW(path.c_str(), nullptr);
                path += L"\\logs";
                CreateDirectoryW(path.c_str(), nullptr);
                g_logDir = path;
                path += L"\\shellhost.log";
                // One previous file kept, as the core does (deskboxes.1.log): it grew without
                // bound (2.9 MB, 34,000 lines on the dev PC in two days). A host still writing
                // it (tests) keeps the rename from happening; it is tried again next start.
                WIN32_FILE_ATTRIBUTE_DATA fa{};
                if (GetFileAttributesExW(path.c_str(), GetFileExInfoStandard, &fa) && (fa.nFileSizeHigh || fa.nFileSizeLow > (2u << 20)))
                    MoveFileExW(path.c_str(), (path.substr(0, path.size() - 4) + L".1.log").c_str(), MOVEFILE_REPLACE_EXISTING);
            }
        }
        // Shared: a second host (tests) and readers can open it while a host runs.
        if (!path.empty()) g_log = _wfsopen(path.c_str(), L"a, ccs=UTF-8", _SH_DENYNO);
    }

    double NowMs()
    {
        LARGE_INTEGER t; QueryPerformanceCounter(&t);
        if (!g_freq.QuadPart) QueryPerformanceFrequency(&g_freq);
        return double(t.QuadPart - g_t0.QuadPart) * 1000.0 / double(g_freq.QuadPart);
    }

    void Log(const wchar_t* fmt, ...)
    {
        wchar_t buf[2048];
        va_list ap; va_start(ap, fmt);
        _vsnwprintf_s(buf, _TRUNCATE, fmt, ap);
        va_end(ap);
        wchar_t line[2200];
        swprintf_s(line, L"[%9.1f] [%5lu] %s\n", NowMs(), GetCurrentThreadId(), buf);
        OutputDebugStringW(line);
        std::lock_guard lk(g_logLock);
        if (g_log) { fputws(line, g_log); fflush(g_log); }
    }

    // ---- crashes -----------------------------------------------------------------------
    // WinUI ends the process for what a handler throws, and tells only the error: by then the
    // stack it was thrown from is gone. So where the last ones were thrown is noted as they are.
    struct Thrown
    {
        DWORD thread;
        double at;
        USHORT n;
        void* from[24];
    };
    static Thrown g_thrown[16];
    static std::atomic<unsigned> g_thrownCount{ 0 };
    static SRWLOCK g_thrownLock = SRWLOCK_INIT;

    static LONG CALLBACK SeeThrown(EXCEPTION_POINTERS* ep)
    {
        constexpr DWORD cpp = 0xE06D7363; // what MSVC raises for `throw`
        if (ep->ExceptionRecord->ExceptionCode == cpp && TryAcquireSRWLockExclusive(&g_thrownLock))
        {
            auto& t = g_thrown[g_thrownCount++ % ARRAYSIZE(g_thrown)];
            t.thread = GetCurrentThreadId();
            t.at = NowMs();
            t.n = RtlCaptureStackBackTrace(1, ARRAYSIZE(t.from), t.from, nullptr);
            ReleaseSRWLockExclusive(&g_thrownLock);
        }
        return EXCEPTION_CONTINUE_SEARCH;
    }

    // Return addresses as " module+0xOFFSET" each.
    static std::wstring Frames(void* const* from, USHORT n)
    {
        std::wstring s;
        for (USHORT k = 0; k < n; k++)
        {
            HMODULE mod = nullptr;
            wchar_t name[MAX_PATH] = L"?";
            if (GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCWSTR)from[k], &mod))
                GetModuleFileNameW(mod, name, MAX_PATH);
            wchar_t one[96];
            swprintf_s(one, L" %.60s+0x%llX", PathFindFileNameW(name), (unsigned long long)((const char*)from[k] - (const char*)mod));
            s += one;
        }
        return s;
    }

    // The crashed thread's calls, from its context (the dump's module offsets alone need the
    // build's PDB; this names our callers in the log). A broken stack ends the walk.
    static USHORT CrashStack(const CONTEXT* cx, void** out, USHORT max)
    {
        USHORT n = 0;
#if defined(_M_X64)
        __try
        {
            CONTEXT c = *cx;
            while (n < max && c.Rip)
            {
                out[n++] = (void*)c.Rip;
                DWORD64 base = 0;
                if (auto fe = RtlLookupFunctionEntry(c.Rip, &base, nullptr))
                {
                    void* handler = nullptr;
                    DWORD64 frame = 0;
                    RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, c.Rip, fe, &c, &handler, &frame, nullptr);
                }
                else
                {
                    // (A leaf: its return address is on top of the stack.)
                    c.Rip = *(DWORD64*)c.Rsp;
                    c.Rsp += 8;
                }
            }
        }
        __except (EXCEPTION_EXECUTE_HANDLER) {}
#else
        (void)cx; (void)out; (void)max;
#endif
        return n;
    }

    void LogThrown()
    {
        Thrown snap[ARRAYSIZE(g_thrown)];
        unsigned last = 0;
        AcquireSRWLockShared(&g_thrownLock);
        last = g_thrownCount.load();
        memcpy(snap, g_thrown, sizeof(snap));
        ReleaseSRWLockShared(&g_thrownLock);
        unsigned known = last < ARRAYSIZE(g_thrown) ? last : ARRAYSIZE(g_thrown), told = 0;
        for (unsigned i = 1; i <= known && told < 3; i++)
        {
            const Thrown& t = snap[(last - i) % ARRAYSIZE(g_thrown)];
            if (t.thread != GetCurrentThreadId()) continue;
            ++told;
            Log(L"  thrown %.1f ms ago from:%s", NowMs() - t.at, Frames(t.from, t.n).c_str());
        }
    }

    static void SaveDump(EXCEPTION_POINTERS* ep, DWORD thread)
    {
        if (g_logDir.empty()) return;
        // The oldest of the three goes.
        std::wstring to;
        FILETIME oldest{ MAXDWORD, MAXDWORD };
        for (wchar_t n = L'1'; n <= L'3'; n++)
        {
            std::wstring p = g_logDir + L"\\shellhost-crash-" + n + L".dmp";
            WIN32_FILE_ATTRIBUTE_DATA fa{};
            if (!GetFileAttributesExW(p.c_str(), GetFileExInfoStandard, &fa)) { to = p; break; }
            if (CompareFileTime(&fa.ftLastWriteTime, &oldest) < 0) { oldest = fa.ftLastWriteTime; to = p; }
        }
        HMODULE dll = LoadLibraryExW(L"dbghelp.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
        auto write = dll ? reinterpret_cast<decltype(&MiniDumpWriteDump)>(GetProcAddress(dll, "MiniDumpWriteDump")) : nullptr;
        if (!write) return;
        HANDLE file = CreateFileW(to.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (file == INVALID_HANDLE_VALUE) return;
        MINIDUMP_EXCEPTION_INFORMATION ei{ thread, ep, FALSE };
        BOOL ok = write(GetCurrentProcess(), GetCurrentProcessId(), file, MINIDUMP_TYPE(MiniDumpNormal | MiniDumpWithThreadInfo | MiniDumpWithUnloadedModules), ep ? &ei : nullptr, nullptr, nullptr);
        DWORD err = GetLastError();
        CloseHandle(file);
        if (ok) Log(L"  dump: %s", to.c_str());
        else Log(L"  no dump (0x%08X)", err);
    }

    void WriteDump(EXCEPTION_POINTERS* ep)
    {
        // From a thread of its own (this one's stack may be used up), and waited for so long only:
        // the crash may hold a lock that it needs.
        struct Ask { EXCEPTION_POINTERS* ep; DWORD thread; };
        static Ask asks[4];
        static std::atomic<unsigned> next{ 0 };
        Ask& ask = asks[next++ % ARRAYSIZE(asks)];
        ask = { ep, GetCurrentThreadId() };
        HANDLE t = CreateThread(nullptr, 0, [](void* a) -> DWORD { auto& k = *static_cast<Ask*>(a); SaveDump(k.ep, k.thread); return 0; }, &ask, 0, nullptr);
        if (!t) return;
        WaitForSingleObject(t, 5000);
        CloseHandle(t);
    }

    // A crash must never put a dialog on the user's screen (no Windows Error Reporting UI, no
    // hard-error box): log the exception and its module offset, then end the process. The core
    // restarts the host (crates/desktop start_host).
    static void EndCrashed(EXCEPTION_POINTERS* ep, const wchar_t* how, DWORD code)
    {
        // (The first to crash tells it; another thread meanwhile waits for the end.)
        static std::atomic<bool> ending{ false };
        if (ending.exchange(true)) Sleep(INFINITE);
        auto* er = ep ? ep->ExceptionRecord : nullptr;
        HMODULE mod = nullptr; wchar_t name[MAX_PATH] = L"?";
        if (er && GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCWSTR)er->ExceptionAddress, &mod))
            GetModuleFileNameW(mod, name, MAX_PATH);
        Log(L"CRASH: %s 0x%08X at %p (%s+0x%llX); exiting without UI", how,
            er ? er->ExceptionCode : 0, er ? er->ExceptionAddress : nullptr, name,
            er && mod ? (unsigned long long)((const char*)er->ExceptionAddress - (const char*)mod) : 0ull);
        if (ep && ep->ContextRecord)
        {
            void* calls[32];
            if (USHORT n = CrashStack(ep->ContextRecord, calls, ARRAYSIZE(calls))) Log(L"  stack:%s", Frames(calls, n).c_str());
        }
        LogThrown();
        WriteDump(ep);
        TerminateProcess(GetCurrentProcess(), er ? er->ExceptionCode : code);
    }

    static LONG WINAPI CrashFilter(EXCEPTION_POINTERS* ep)
    {
        EndCrashed(ep, L"exception", 1);
        return EXCEPTION_EXECUTE_HANDLER;
    }

    static void WINAPI FailFast(PEXCEPTION_RECORD er, PCONTEXT cx, DWORD)
    {
        EXCEPTION_POINTERS ep{ er, cx };
        EndCrashed(er && cx ? &ep : nullptr, L"fail-fast", 4);
    }

    // (WinUI's libraries get it by name, too.)
    static FARPROC WINAPI GetProc(HMODULE mod, LPCSTR name)
    {
        if (!IS_INTRESOURCE(name) && strcmp(name, "RaiseFailFastException") == 0) return reinterpret_cast<FARPROC>(FailFast);
        return GetProcAddress(mod, name);
    }

    // `name` imported by `mod`: our function in its place.
    static bool ReplaceImport(HMODULE mod, const char* name, void* with)
    {
        auto base = reinterpret_cast<BYTE*>(mod);
        auto nt = reinterpret_cast<IMAGE_NT_HEADERS*>(base + reinterpret_cast<IMAGE_DOS_HEADER*>(base)->e_lfanew);
        auto& dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
        if (!dir.Size) return false;
        bool done = false;
        for (auto d = reinterpret_cast<IMAGE_IMPORT_DESCRIPTOR*>(base + dir.VirtualAddress); d->Name && d->OriginalFirstThunk; d++)
        {
            auto names = reinterpret_cast<IMAGE_THUNK_DATA*>(base + d->OriginalFirstThunk);
            auto slots = reinterpret_cast<IMAGE_THUNK_DATA*>(base + d->FirstThunk);
            for (; names->u1.AddressOfData; names++, slots++)
            {
                if (IMAGE_SNAP_BY_ORDINAL(names->u1.Ordinal)) continue;
                if (strcmp(reinterpret_cast<IMAGE_IMPORT_BY_NAME*>(base + names->u1.AddressOfData)->Name, name) != 0) continue;
                DWORD was = 0;
                if (!VirtualProtect(&slots->u1.Function, sizeof(void*), PAGE_READWRITE, &was)) continue;
                slots->u1.Function = reinterpret_cast<ULONGLONG>(with);
                VirtualProtect(&slots->u1.Function, sizeof(void*), was, &was);
                done = true;
            }
        }
        return done;
    }

    // WinUI runs our handlers inside filters of its own, which end the process with
    // RaiseFailFastException: past CrashFilter, with nothing logged, and where Windows Error
    // Reporting is turned off with a "System Error" box over the desktop (it overrides
    // SetErrorMode), the process frozen until somebody answers it.
    void WatchFailFast()
    {
        for (auto dll : { L"CoreMessagingXP.dll", L"Microsoft.UI.Xaml.dll", L"Microsoft.UI.Xaml.Controls.dll", L"Microsoft.UI.Input.dll", L"dcompi.dll", L"dwmcorei.dll", L"combase.dll" })
            if (HMODULE mod = GetModuleHandleW(dll))
            {
                bool direct = ReplaceImport(mod, "RaiseFailFastException", FailFast);
                bool named = ReplaceImport(mod, "GetProcAddress", GetProc);
                if (!direct && !named) Log(L"fail-fasts of %s are not seen", dll);
            }
    }

    void WatchCrashes()
    {
        SetUnhandledExceptionFilter(CrashFilter);
        AddVectoredExceptionHandler(0, SeeThrown);
        // (An exception from a function that must not throw ends the process past every filter.)
        std::set_terminate([] { EndCrashed(nullptr, L"std::terminate", 3); });
        ULONG stack = 64 * 1024; // for the crash filter, when a stack is used up
        SetThreadStackGuarantee(&stack);
    }

    std::wstring Utf8ToWide(const std::string& s)
    {
        if (s.empty()) return {};
        int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), (int)s.size(), nullptr, 0);
        std::wstring w(n, L'\0');
        MultiByteToWideChar(CP_UTF8, 0, s.data(), (int)s.size(), w.data(), n);
        return w;
    }
    std::string WideToUtf8(const std::wstring& w)
    {
        if (w.empty()) return {};
        int n = WideCharToMultiByte(CP_UTF8, 0, w.data(), (int)w.size(), nullptr, 0, nullptr, nullptr);
        std::string s(n, '\0');
        WideCharToMultiByte(CP_UTF8, 0, w.data(), (int)w.size(), s.data(), n, nullptr, nullptr);
        return s;
    }

    void TrimMemorySoon()
    {
        static winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer timer{ nullptr };
        if (!timer)
        {
            auto q = winrt::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread();
            if (!q) return;
            timer = q.CreateTimer();
            timer.IsRepeating(false);
            timer.Interval(std::chrono::seconds(4));
            timer.Tick([](auto&&, auto&&)
            {
                PROCESS_MEMORY_COUNTERS pmc{ sizeof(pmc) };
                GetProcessMemoryInfo(GetCurrentProcess(), &pmc, sizeof(pmc));
                SetProcessWorkingSetSize(GetCurrentProcess(), (SIZE_T)-1, (SIZE_T)-1);
                Log(L"memory trimmed (working set was %u MB)", (unsigned)(pmc.WorkingSetSize >> 20));
            });
        }
        timer.Stop();
        timer.Start();
    }
}

