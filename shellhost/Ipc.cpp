// Named-pipe server: the core (deskboxes.exe) asks the host for menus. Protocol in
// docs/ARCHITECTURE.md §11: u32 LE length + UTF-8 JSON { "v":1, "t":type, "id":n, ... }.
//
// Threads: a reader thread blocks on the pipe and posts each message to the XAML UI thread,
// where all shell work runs (handlers and their class factories are bound to that STA).
// The pipe handle is overlapped so a pending read never blocks a write from the UI thread.
// When the core disconnects, the host exits: it never outlives its core.

#include "pch.h"
#include "Ipc.h"
#include "Log.h"
#include "MenuModel.h"
#include "MenuView.h"
#include "Settings.h"
#include <powrprof.h>
#pragma comment(lib, "powrprof.lib")

using namespace winrt;
using namespace winrt::Windows::Data::Json;

namespace dbx
{
    namespace
    {
        HANDLE g_pipe = INVALID_HANDLE_VALUE;
        std::mutex g_writeLock;
        winrt::Microsoft::UI::Dispatching::DispatcherQueue g_ui{ nullptr };
        std::shared_ptr<BuiltMenu> g_prefetched;   // last prefetch result (the shell's part)
        std::wstring g_prefetchKey;
        // The desktop background's menu, the shell's part built ahead: at the host's start, and
        // again after each time it was shown (a built menu is used once). Its classic part has no
        // Paste or Undo (the desktop view's own, added per show), so nothing in it goes stale
        // with the clipboard. A right-click on the desktop then only has to draw (it was built
        // at show: 70-80 ms of shell handlers before anything was drawn).
        std::shared_ptr<BuiltMenu> g_readyBg;
        std::wstring g_readyBgKey;
        // What other apps put in a menu changes with nothing said (an entry made in the app itself,
        // another icon). So no menu built before the pointer last came to the desktop is used, less
        // a moment (closed and asked for again), and none for longer than this.
        double g_usableFrom = 0;
        constexpr double kJustBuilt = 3000, kMenuKept = 5 * 60000;
        bool Usable(const BuiltMenu& m) { return m.builtAt >= g_usableFrom && NowMs() - m.builtAt < kMenuKept; }
        MenuRequest g_lastBgReq;                   // what the next one is built for
        void BgAheadSoon(int ms);
        double g_settingsOpenId = 0;
        bool g_menuOpen = false;
        double g_menuId = 0;                // ... of which "show"
        bool g_bgWanted = false;            // a desktop menu is to be built once no menu is open
        JsonObject g_nextShow{ nullptr };   // a "show" that came while a menu was open
        double g_nextShowAt = 0;            // when it came
        std::atomic<uint64_t> g_prefetchSeq{ 0 };   // prefetches read from the pipe so far
        std::atomic<int> g_showsWaiting{ 0 };       // shows read, not handled yet
        // The reader can revoke a request while the UI thread is in a shell extension.
        // Only the latest show can still open. An old cancellation cannot revoke a newer one.
        std::atomic<double> g_latestShow{ -1 };
        uint64_t g_registrationVersion = 0; // UI thread only, including the scan completion
        void Prewarm();
        // The first menu is built ahead once the core has its "ready" (0) and the package scan
        // is done (1), a moment later (what the core asks for first, as Settings, goes first).
        bool g_said[2] = { false, false };
        void PrewarmSoon()
        {
            static bool started = false;
            if (started || !g_said[0] || !g_said[1]) return;
            started = true;
            // At low priority: anything the core asked for meanwhile goes first (it waited 400 ms
            // on a timer for that, and the first menu was ready only 1.4 s after the core started).
            g_ui.TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [] { Guarded(L"the first menu built ahead", [] { Prewarm(); }); });
        }
        void RecycleWhenIdle(const wchar_t* why);

        HPOWERNOTIFY g_powerSleep = nullptr;
        HPOWERNOTIFY g_powerScreens = nullptr;
        HANDLE g_writeEv = nullptr;

        // Nothing is begun any more once this was asked (messages of the core's may still wait in
        // the queue, and menus and windows made as WinUI ends crash it).
        bool g_ending = false;
        void EndHost()
        {
            if (std::exchange(g_ending, true)) return;
            if (auto h = std::exchange(g_powerSleep, nullptr)) PowerUnregisterSuspendResumeNotification(h);
            if (auto h = std::exchange(g_powerScreens, nullptr)) PowerSettingUnregisterNotification(h);
            Guarded(L"ending the menu", [] { EndMenuView(); });
            winrt::Microsoft::UI::Xaml::Application::Current().Exit();
        }

        bool IoWait(BOOL ok, OVERLAPPED& ov, DWORD& n)
        {
            if (!ok && GetLastError() != ERROR_IO_PENDING) return false;
            return GetOverlappedResult(g_pipe, &ov, &n, TRUE) != FALSE;
        }

        bool ReadExact(HANDLE ev, void* buf, DWORD size)
        {
            BYTE* p = static_cast<BYTE*>(buf);
            OVERLAPPED ov{}; ov.hEvent = ev;
            if (!ev) return false;
            bool ok = true;
            while (size && ok)
            {
                DWORD n = 0; ResetEvent(ev);
                ok = IoWait(ReadFile(g_pipe, p, size, nullptr, &ov), ov, n) && n > 0;
                p += n; size -= n;
            }
            return ok;
        }

        bool Send(JsonObject const& o)
        {
            o.SetNamedValue(L"v", JsonValue::CreateNumberValue(1));
            std::string body = WideToUtf8(o.Stringify().c_str());
            if (body.empty() || body.size() > (16u << 20)) return false;
            uint32_t len = (uint32_t)body.size();
            std::string frame;
            frame.resize(4 + body.size());
            memcpy(frame.data(), &len, 4);
            memcpy(frame.data() + 4, body.data(), body.size());
            std::lock_guard lock(g_writeLock);
            if (g_pipe == INVALID_HANDLE_VALUE) return false;
            if (!g_writeEv) g_writeEv = CreateEventW(nullptr, TRUE, FALSE, nullptr);
            if (!g_writeEv) return false;
            OVERLAPPED ov{}; ov.hEvent = g_writeEv;
            ResetEvent(g_writeEv);
            DWORD n = 0;
            bool ok = IoWait(WriteFile(g_pipe, frame.data(), (DWORD)frame.size(), nullptr, &ov), ov, n) && n == (DWORD)frame.size();
            DWORD err = ok ? 0 : GetLastError();
            if (!ok) Log(L"pipe write failed (%lu)", err);
            return ok;
        }

        JsonObject Msg(const wchar_t* type, double id)
        {
            JsonObject o;
            o.SetNamedValue(L"t", JsonValue::CreateStringValue(type));
            o.SetNamedValue(L"id", JsonValue::CreateNumberValue(id));
            return o;
        }

        // A "show" is over: the menu closed, or did not open (`error`).
        void SendClosed(double id, const std::wstring& invoked, const wchar_t* error = nullptr)
        {
            auto c = Msg(L"closed", id);
            c.SetNamedValue(L"invoked", invoked.empty() ? JsonValue::CreateNullValue() : JsonValue::CreateStringValue(invoked));
            if (error) c.SetNamedValue(L"error", JsonValue::CreateStringValue(error));
            Send(c);
        }

        JsonValue Field(JsonObject const& o, const wchar_t* key, JsonValueType type)
        {
            if (!o.HasKey(key)) return nullptr;
            auto value = o.GetNamedValue(key);
            return value.ValueType() == type ? value : nullptr;
        }

        std::wstring Str(JsonObject const& o, const wchar_t* k)
        {
            auto v = Field(o, k, JsonValueType::String);
            return v ? std::wstring(v.GetString().c_str()) : std::wstring();
        }

        bool Bool(JsonObject const& o, const wchar_t* k, bool fallback = false)
        {
            auto v = Field(o, k, JsonValueType::Boolean);
            return v ? v.GetBoolean() : fallback;
        }

        double Number(JsonObject const& o, const wchar_t* k)
        {
            auto v = Field(o, k, JsonValueType::Number);
            return v ? v.GetNumber() : 0;
        }

        std::vector<MenuEntry> Entries(JsonArray const& a)
        {
            std::vector<MenuEntry> out;
            for (auto const& x : a)
            {
                if (x.ValueType() != JsonValueType::Object) continue;
                auto o = x.GetObject();
                MenuEntry e;
                e.source = Source::Deskboxes;
                e.separator = Bool(o, L"separator");
                e.id = Str(o, L"id");
                // "@dll,-id": Windows' own text for an entry Explorer has too (View, Sort by).
                std::wstring text = Str(o, L"text");
                if (!text.empty() && text[0] == L'@')
                {
                    wchar_t buf[512]{};
                    if (SUCCEEDED(SHLoadIndirectString(text.c_str(), buf, ARRAYSIZE(buf), nullptr))) text = buf;
                }
                e.text = StripMnemonic(text, &e.accessKey);
                e.glyph = Str(o, L"glyph");
                e.iconRef = Str(o, L"icon"); // "path,index"
                e.color = Str(o, L"color");
                e.checked = Bool(o, L"checked");
                e.radio = Bool(o, L"radio");
                e.checkable = Bool(o, L"checkable");
                e.disabled = !Bool(o, L"enabled", true);
                e.packageFamily = Str(o, L"placement"); // InsertExtras reads the placement here
                if (auto children = Field(o, L"children", JsonValueType::Array))
                {
                    e.children = Entries(children.GetArray());
                    e.hasSubmenu = true;
                    e.childrenLoaded = true;
                }
                out.push_back(std::move(e));
            }
            return out;
        }

        MenuRequest Request(JsonObject const& o)
        {
            MenuRequest r;
            r.background = Str(o, L"kind") == L"background";
            r.ownOnly = Str(o, L"kind") == L"own";
            r.folder = Str(o, L"folder");
            if (auto items = Field(o, L"items", JsonValueType::Array))
                for (auto const& x : items.GetArray())
                    if (x.ValueType() == JsonValueType::String) r.items.push_back(x.GetString().c_str());
            r.shift = Bool(o, L"shift");
            r.keyboard = Bool(o, L"keyboard");
            r.coreUndo = Bool(o, L"undo");
            r.coreRedo = Bool(o, L"redo");
            r.coreUndoText = Str(o, L"undo_text");
            r.coreRedoText = Str(o, L"redo_text");
            r.desktop = r.background && (r.folder.empty() || Bool(o, L"desktop"));
            r.pt.x = (LONG)Number(o, L"x");
            r.pt.y = (LONG)Number(o, L"y");
            r.owner = (HWND)(uintptr_t)Number(o, L"owner");
            if (auto extra = Field(o, L"extra", JsonValueType::Array)) r.extra = Entries(extra.GetArray());
            if (auto own = Field(o, L"own", JsonValueType::Object))
                for (auto const& kv : own.GetObject())
                    if (kv.Value().ValueType() == JsonValueType::Array) r.ownChildren[kv.Key().c_str()] = Entries(kv.Value().GetArray());
            if (auto look = Field(o, L"look", JsonValueType::Object)) r.look = look.GetObject().Stringify().c_str();
            return r;
        }

        // Cache key of the shell's part of a menu: what decides it (not the position, nor
        // Deskboxes' entries: AssembleMenu adds those at show).
        std::wstring Key(const MenuRequest& r)
        {
            std::wstring k = r.background ? L"bg|" + r.folder : L"items";
            // A folder box gets Paste from the shell itself. Rebuild that menu after a
            // copy or cut. Desktop Paste is assembled afresh even on a cache hit.
            if (!r.desktop) k += L"|clip:" + std::to_wstring(GetClipboardSequenceNumber());
            for (auto& i : r.items) k += L"|" + i;
            if (r.shift) k += L"|shift";
            return k;
        }

        // The desktop background's shell part, built now for the next right-click.
        void BuildBgAhead()
        {
            // Later (MenuOver).
            if (g_ending) return;
            if (g_menuOpen || g_showsWaiting.load() > 0) { g_bgWanted = true; return; }
            MenuRequest r = g_lastBgReq;
            r.background = true; r.desktop = true; r.shift = false; r.keyboard = false;
            r.extra.clear(); r.ownChildren.clear();
            auto m = BuildShellMenu(r);
            if (!m->shellOk) { g_readyBg.reset(); return; }
            Log(L"desktop background menu built ahead: classic %.1f, packaged %.1f, total %.1f ms", m->msClassic, m->msPackaged, m->msTotal);
            g_readyBg = std::move(m);
            g_readyBgKey = Key(r);
        }

        winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer g_bgTimer{ nullptr };
        void BgAheadSoon(int ms)
        {
            auto& t = g_bgTimer;
            if (!t)
            {
                t = g_ui.CreateTimer();
                t.IsRepeating(false);
                t.Tick([](auto&&, auto&&) { Guarded(L"the desktop menu built ahead", [] { BuildBgAhead(); }); });
            }
            t.Stop();
            t.Interval(std::chrono::milliseconds(ms));
            t.Start();
        }

        // No menu is open any more, or the one asked for did not open: the next desktop menu is
        // built, if it is to be, while nothing else goes on.
        void MenuOver(bool bg)
        {
            if (std::exchange(g_bgWanted, false) || bg) BgAheadSoon(400);
        }

        void HandleSafely(JsonObject const& o);

        // Optional startup work (folder and picture handlers). Space the calls out so
        // a real request need never wait behind a batch of cold shell extensions.
        void WarmLater(JsonObject const& o)
        {
            static std::vector<JsonObject> pending;
            static winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer timer{ nullptr };
            if (!timer)
            {
                timer = g_ui.CreateTimer();
                timer.Interval(std::chrono::milliseconds(1500));
                timer.IsRepeating(true);
                timer.Tick([](auto&& t, auto&&)
                {
                    if (pending.empty() || g_ending || g_menuOpen || g_showsWaiting.load() || g_nextShow || HostWindowsOpen())
                    {
                        pending.clear();
                        t.Stop();
                        return;
                    }
                    auto next = pending.front();
                    pending.erase(pending.begin());
                    if (pending.empty()) t.Stop();
                    Guarded(L"warming shell handlers", [&]
                    {
                        auto r = Request(next);
                        auto m = BuildShellMenu(r);
                        Log(L"warm %zu item(s): classic %.1f, packaged %.1f, total %.1f ms", r.items.size(), m->msClassic, m->msPackaged, m->msTotal);
                    });
                });
            }
            if (pending.size() < 2) pending.push_back(o);
            timer.Start();
        }

        // A dismissed single-file menu can survive an intervening background click.
        // Expire the one cached selection even if the user never opens another menu.
        void KeepPrefetch(std::shared_ptr<BuiltMenu> m, std::wstring const& key)
        {
            static winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer expiry{ nullptr };
            if (!expiry)
            {
                expiry = g_ui.CreateTimer();
                expiry.IsRepeating(false);
                expiry.Interval(std::chrono::seconds(30));
                expiry.Tick([](auto&&, auto&&) { g_prefetched.reset(); g_prefetchKey.clear(); });
            }
            g_prefetched = std::move(m);
            g_prefetchKey = key;
            expiry.Stop();
            expiry.Start();
        }

        // Menus built ahead may miss something: none of them is used.
        void DropMenus()
        {
            ++g_registrationVersion;
            g_prefetched.reset();
            g_prefetchKey.clear();
            if (g_readyBg) { g_readyBg.reset(); BgAheadSoon(1000); }
        }

        bool PrefetchMatches(std::wstring const& key)
        {
            return g_prefetched && g_prefetched->shellOk && g_prefetchKey == key && Usable(*g_prefetched) &&
                NowMs() - g_prefetched->builtAt < 30000 && CommandsAlive(*g_prefetched);
        }

        void Handle(JsonObject const& o)
        {
            auto t = Str(o, L"t");
            double id = Number(o, L"id");
            if (t == L"hello")
            {
                auto m = Msg(L"ready", id);
                m.SetNamedValue(L"proto", JsonValue::CreateNumberValue(1));
                Send(m);
                // Only now the first menu is built ahead: before, "ready" (and with it every
                // menu and Settings) waited behind it, 0.6-2.8 s after the host started.
                g_said[0] = true;
                PrewarmSoon();
            }
            else if (t == L"prefetch")
            {
                // Build ahead (on hover / selection) so "show" only has to draw.
                MenuRequest r = Request(o);
                std::wstring key = Key(r);
                // Held already (a dismissed menu is kept, and the core asks for the selection's
                // again after every menu): not built twice, 40-300 ms of shell handlers each.
                // Only a recent one: the files may have changed since (a file made a folder).
                if (PrefetchMatches(key))
                {
                    Log(L"prefetch %zu item(s): held already (built %.0f ms before)", r.items.size(), NowMs() - g_prefetched->builtAt);
                    return;
                }
                // The key goes with the menu only once it is built: a build that throws must not
                // leave the old selection's menu under the new selection's key.
                g_prefetched.reset(); g_prefetchKey.clear();
                std::shared_ptr<BuiltMenu> m = BuildShellMenu(r);
                KeepPrefetch(m, key);
                Log(L"prefetch %zu item(s): resolve %.1f, classic %.1f, packaged %.1f, total %.1f ms",
                    r.items.size(), m->msResolve, m->msClassic, m->msPackaged, m->msTotal);
            }
            else if (t == L"warm")
            {
                WarmLater(o);
            }
            else if (t == L"cancelMenu")
            {
                if (g_menuOpen && g_menuId == Number(o, L"target")) HideMenuView();
            }
            else if (t == L"show")
            {
                auto cancelled = [id] { return g_latestShow.load() != id; };
                if (cancelled())
                {
                    SendClosed(id, L"");
                    MenuOver(false);
                    return;
                }
                // A right-click elsewhere while a menu is open: that menu closes and the new one
                // opens where the click was, as Explorer's do.
                if (g_menuOpen)
                {
                    Log(L"show %.0f: closing the open menu first", id);
                    g_nextShowAt = NowMs();
                    if (auto before = std::exchange(g_nextShow, o))
                        SendClosed(Number(before, L"id"), L"", L"a newer one was asked for");
                    HideMenuView(true);
                    return;
                }
                double t0 = NowMs();
                // The UI thread is on it (see "got").
                Send(Msg(L"building", id));
                MenuRequest r = Request(o);
                std::shared_ptr<BuiltMenu> m;
                // Reuse only the shell part. Assemble the desktop's own entries afresh.
                const std::wstring key = Key(r);
                const bool desktopBg = r.background && r.desktop && !r.ownOnly;
                const auto registrations = g_registrationVersion;
                if (!r.ownOnly && PrefetchMatches(key))
                {
                    m = g_prefetched;
                    Log(L"show %zu item(s): prefetched %.0f ms before", r.items.size(), NowMs() - m->builtAt);
                }
                else if (desktopBg && g_readyBg && g_readyBgKey == key && Usable(*g_readyBg) && CommandsAlive(*g_readyBg))
                {
                    m = g_readyBg;
                    g_readyBg.reset();
                    Log(L"show: desktop background built ahead %.1f s before", (NowMs() - m->builtAt) / 1000.0);
                }
                else
                {
                    m = BuildShellMenu(r);
                    if (!r.ownOnly)
                        Log(L"show %zu item(s): built at show (%s): resolve %.1f, classic %.1f, packaged %.1f, total %.1f ms",
                            r.items.size(), !g_prefetched ? L"no prefetch" : g_prefetchKey != key ? L"prefetch key differed" : L"prefetch not usable",
                            m->msResolve, m->msClassic, m->msPackaged, m->msTotal);
                }
                if (!desktopBg || (g_prefetched && g_prefetched->req.items.size() != 1))
                {
                    g_prefetched.reset();
                    g_prefetchKey.clear();
                }
                if (cancelled())
                {
                    SendClosed(id, L"");
                    MenuOver(desktopBg);
                    return;
                }
                AssembleMenu(*m, r);
                if (desktopBg) g_lastBgReq = r;
                if (m->row.empty() && m->list.empty())
                {
                    SendClosed(id, L"", L"empty menu");
                    MenuOver(false);
                    return;
                }
                Log(L"show %.0f: opening the menu view", id);
                g_menuOpen = true;
                g_menuId = id;
                MenuViewEvents ev;
                ev.cancelled = cancelled;
                ev.opened = [id, t0, received = Number(o, L"_received")](double) {
                    auto s = Msg(L"shown", id);
                    s.SetNamedValue(L"ms", JsonValue::CreateNumberValue(NowMs() - received));
                    Log(L"show %.0f: %.1f ms from pipe to opened (%.1f ms queued)", id, NowMs() - received, t0 - received);
                    Send(s);
                };
                ev.command = [id, m](const std::wstring& cmd) {
                    auto c = Msg(L"command", id);
                    c.SetNamedValue(L"cmd", JsonValue::CreateStringValue(cmd));
                    if (cmd == L"copy" || cmd == L"cut")
                    {
                        // Keep the menu's exact selection even if its box rolls up.
                        JsonArray items;
                        for (const auto& path : m->req.items) items.Append(JsonValue::CreateStringValue(path));
                        c.SetNamedValue(L"items", items);
                    }
                    Send(c);
                };
                // Opened, but nothing of it on a screen (MenuView): the core asks a fresh host to
                // show it again, and this one makes way (RecycleWhenIdle).
                auto nothing = std::make_shared<bool>(false);
                ev.nothingShown = [nothing] { *nothing = true; RecycleWhenIdle(L"a menu showed nothing"); };
                ev.done = [id, nothing, desktopBg, m, key, registrations, own = r.ownOnly](const std::wstring& invoked) {
                    g_menuOpen = false;
                    // Dismissed (nothing run, nothing changed): its shell part is kept for the
                    // next right-click on the same place, which often comes within a second or
                    // two, before a new one could be built ahead (130-150 ms at show otherwise).
                    if (!invoked.empty()) { g_prefetched.reset(); g_prefetchKey.clear(); }
                    bool kept = false;
                    if (invoked.empty() && !*nothing && !own && m->shellOk && registrations == g_registrationVersion && Usable(*m))
                    {
                        if (desktopBg && !g_readyBg) { g_readyBg = m; g_readyBgKey = key; kept = true; }
                        else if (!desktopBg && !g_prefetched) { KeepPrefetch(m, key); kept = true; }
                    }
                    MenuOver(desktopBg && !kept);
                    SendClosed(id, invoked, *nothing ? L"nothing shown" : nullptr);
                    // The menu asked for while this one was open.
                    if (g_nextShow)
                    {
                        auto next = g_nextShow;
                        g_nextShow = nullptr;
                        Log(L"show %.0f: the open menu closed in %.0f ms", Number(next, L"id"), NowMs() - g_nextShowAt);
                        // After the old view is torn down (queued by its Closed handler).
                        g_ui.TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [next] { HandleSafely(next); });
                    }
                };
                ShowMenuView(m, std::move(ev));
            }
            else if (t == L"settings")
            {
                bool open = Bool(o, L"open");
                if (open) g_settingsOpenId = id;
                ShowSettings(o, open, [](JsonObject m)
                {
                    m.SetNamedValue(L"t", JsonValue::CreateStringValue(L"setting"));
                    m.SetNamedValue(L"id", JsonValue::CreateNumberValue(0));
                    Send(m);
                });
            }
            else if (t == L"colorpicker")
            {
                ShowColorPicker(o, [](JsonObject m)
                {
                    m.SetNamedValue(L"t", JsonValue::CreateStringValue(L"setting"));
                    m.SetNamedValue(L"id", JsonValue::CreateNumberValue(0));
                    Send(m);
                });
            }
            else if (t == L"dialog")
            {
                ShowDialog(o, [](JsonObject m)
                {
                    m.SetNamedValue(L"t", JsonValue::CreateStringValue(L"setting"));
                    m.SetNamedValue(L"id", JsonValue::CreateNumberValue(0));
                    Send(m);
                });
            }
            else if (t == L"places")
                ShowPlaces(o);
            else if (t == L"undoReady")
                UndoReady();
            // Another app takes a file type over, or a program was installed: menus built before
            // may miss its entries.
            else if (t == L"typesChanged")
                DropMenus();
            // Settings > General > Icon cache: nothing kept from before.
            else if (t == L"resetCaches")
            {
                ForgetMenuIcons();
                LoadPackagedRegistrations(true);
                DropMenus();
            }
            // The pointer came to the desktop: the next right-click may be a moment away. (It only
            // passed over it: nothing is built.)
            else if (t == L"pointer")
            {
                if (!Bool(o, L"on")) { if (g_bgTimer) g_bgTimer.Stop(); return; }
                g_usableFrom = NowMs() - kJustBuilt;
                if (g_prefetched && !Usable(*g_prefetched)) { g_prefetched.reset(); g_prefetchKey.clear(); }
                if (g_readyBg && !Usable(*g_readyBg)) g_readyBg.reset();
                if (!g_readyBg) BgAheadSoon(150);
            }
            else if (t == L"quit")
            {
                Log(L"quit requested");
                EndHost();
            }
            else Log(L"pipe: unknown message type '%s' ignored", t.c_str());
        }

        // A message that could not be carried out is answered all the same: the core waited for
        // a menu that was never to come (and ended this host for it, 30 s later), and every later
        // "show" for the one thought open.
        void HandleSafely(JsonObject const& o)
        {
            if (g_ending) return;
            std::wstring what = L"a message";
            Guarded(L"a message", [&] { what = L"message '" + Str(o, L"t") + L"'"; });
            if (Guarded(what.c_str(), [&] { Handle(o); })) return;
            Guarded(L"its answer", [&]
                {
                    auto t = Str(o, L"t");
                    double id = Number(o, L"id");
                    if (t == L"show")
                    {
                        if (g_menuOpen && g_menuId == id) g_menuOpen = false;
                        SendClosed(id, L"", L"menu view failed");
                        MenuOver(false);
                    }
                    else if (t == L"settings" && Bool(o, L"open") && !HostWindowsOpen())
                        Send(Msg(L"settingsClosed", id));
                    else if (t == L"dialog")
                    {
                        // Not shown: answered as cancelled, so the core asks the next one.
                        JsonObject m;
                        m.SetNamedValue(L"t", JsonValue::CreateStringValue(L"setting"));
                        m.SetNamedValue(L"id", JsonValue::CreateNumberValue(0));
                        m.SetNamedValue(L"scope", JsonValue::CreateStringValue(L"dialog"));
                        m.SetNamedValue(L"dialog", JsonValue::CreateNumberValue(Number(o, L"dialog")));
                        m.SetNamedValue(L"ok", JsonValue::CreateBooleanValue(false));
                        Send(m);
                    }
                });
        }

        void Prewarm()
        {
            // Pay the package scan and the out-of-process activations once, before the first
            // right-click (cold build ~0.6 s vs ~25-75 ms warm; REPORT.md §7).
            // That build is kept: the first right-click on the desktop uses it.
            double t0 = NowMs();
            LoadPackagedRegistrations();
            if (!g_readyBg) BuildBgAhead();
            Log(L"prewarm: desktop background menu in %.1f ms", NowMs() - t0);
        }

        // After a sleep, or the screens going off and on, WinUI's menus could stay broken in this
        // process: a right-click showed nothing until the host was ended by hand (WinUI popups have
        // known faults of this kind with no fix: microsoft-ui-xaml#11068, #9832). So an open menu
        // is closed before the PC sleeps, and afterwards this host makes way for a fresh one as
        // soon as no menu or window of it is open (the core starts the next at once, and it builds
        // the first menu ahead again). MenuView also checks every menu it opens (MenuShowsNothing).
        bool g_recycle = false;
        const wchar_t* g_recycleWhy = L"";
        winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer g_recycleTimer{ nullptr };

        bool RecycleBusy()
        {
            if (g_menuOpen || g_nextShow || g_showsWaiting.load() || HostWindowsOpen()) return true;
            bool visible = false;
            EnumWindows([](HWND hwnd, LPARAM flag) -> BOOL
            {
                DWORD pid = 0;
                GetWindowThreadProcessId(hwnd, &pid);
                if (pid != GetCurrentProcessId() || !IsWindowVisible(hwnd)) return TRUE;
                *reinterpret_cast<bool*>(flag) = true;
                return FALSE;
            }, reinterpret_cast<LPARAM>(&visible));
            return visible;
        }

        void RecycleNow()
        {
            if (!g_recycle || RecycleBusy()) return;
            Log(L"recycling: %s; a fresh host takes over", g_recycleWhy);
            if (g_recycleTimer) g_recycleTimer.Stop();
            // The core sees the pipe close and starts the next host (crates/desktop start_host).
            g_ui.TryEnqueue([]
            {
                if (RecycleBusy()) g_recycleTimer.Start();
                else EndHost();
            });
        }

        void RecycleWhenIdle(const wchar_t* why)
        {
            if (g_recycle) return;
            g_recycle = true;
            g_recycleWhy = why;
            g_recycleTimer = g_ui.CreateTimer();
            g_recycleTimer.Interval(std::chrono::seconds(2));
            g_recycleTimer.Tick([](auto&&, auto&&) { RecycleNow(); });
            g_recycleTimer.Start();
            RecycleNow();
        }

        ULONG CALLBACK OnPower(PVOID, ULONG type, PVOID setting)
        {
            if (type == PBT_APMSUSPEND)
                g_ui.TryEnqueue([] { if (g_menuOpen) { Log(L"the PC sleeps: closing the open menu"); HideMenuView(); } });
            else if (type == PBT_APMRESUMEAUTOMATIC)
                g_ui.TryEnqueue([] { RecycleWhenIdle(L"the PC woke from sleep"); });
            else if (type == PBT_POWERSETTINGCHANGE && setting)
            {
                // The screens (GUID_CONSOLE_DISPLAY_STATE: 0 off, 1 on, 2 dimmed). Off and on again
                // can be monitors that were disconnected and connected again.
                static std::atomic<DWORD> last{ 1 };
                auto* ps = static_cast<POWERBROADCAST_SETTING*>(setting);
                if (ps->PowerSetting == GUID_CONSOLE_DISPLAY_STATE && ps->DataLength >= sizeof(DWORD))
                {
                    DWORD now = *reinterpret_cast<DWORD*>(ps->Data);
                    DWORD before = last.exchange(now);
                    if (now == 1 && before == 0)
                        g_ui.TryEnqueue([] { RecycleWhenIdle(L"the screens came back on"); });
                    else if (now == 0)
                        g_ui.TryEnqueue([] { if (g_menuOpen) HideMenuView(); });
                }
            }
            return 0;
        }

        void WatchPower()
        {
            static DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS p{ OnPower, nullptr };
            DWORD e1 = PowerRegisterSuspendResumeNotification(DEVICE_NOTIFY_CALLBACK, &p, &g_powerSleep);
            DWORD e2 = PowerSettingRegisterNotification(&GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_CALLBACK, &p, &g_powerScreens);
            if (e1 || e2) Log(L"power notifications: sleep %lu, screens %lu", e1, e2);
        }

        void ReaderThread()
        {
            winrt::init_apartment(winrt::apartment_type::multi_threaded);
            HANDLE readEv = CreateEventW(nullptr, TRUE, FALSE, nullptr);
            bool connected = false;
            if (readEv)
            {
                OVERLAPPED ov{}; ov.hEvent = readEv;
                DWORD n = 0;
                BOOL c = ConnectNamedPipe(g_pipe, &ov);
                connected = c || GetLastError() == ERROR_PIPE_CONNECTED || (GetLastError() == ERROR_IO_PENDING && GetOverlappedResultEx(g_pipe, &ov, &n, 60000, FALSE));
                // (No core within a minute, twice what it tries for: it ended while this started.)
                if (!connected && CancelIoEx(g_pipe, &ov)) GetOverlappedResult(g_pipe, &ov, &n, TRUE);
            }
            if (!connected) Log(L"pipe connect failed (%lu)", GetLastError());
            else
            {
                Log(L"pipe: core connected");
                for (;;)
                {
                    uint32_t len = 0;
                    if (!ReadExact(readEv, &len, 4)) break;
                    if (len == 0 || len > (16u << 20)) { Log(L"pipe: bad frame length %u", len); break; }
                    std::string body(len, '\0');
                    if (!ReadExact(readEv, body.data(), len)) break;
                    double at = NowMs();
                    std::wstring text = Utf8ToWide(body);
                    JsonObject o{ nullptr };
                    if (!JsonObject::TryParse(text, o))
                    {
                        Log(L"pipe: bad message: %.200s", text.c_str());
                        continue;
                    }
                    auto type = Str(o, L"t");
                    // Skip stale prefetches on the UI thread when a real request is waiting.
                    bool isPrefetch = type == L"prefetch";
                    bool isShow = type == L"show";
                    // Warming (see "warm") is of no use once a menu is asked for: not built then.
                    bool isWarm = type == L"warm";
                    uint64_t seq = isPrefetch ? ++g_prefetchSeq : 0;
                    if (type == L"cancelMenu")
                    {
                        double target = Number(o, L"target");
                        g_latestShow.compare_exchange_strong(target, -1);
                    }
                    if (isShow)
                    {
                        ++g_showsWaiting;
                        g_latestShow.store(Number(o, L"id"));
                        o.SetNamedValue(L"_received", JsonValue::CreateNumberValue(at));
                    }
                    // A show is acknowledged at once, from here: the core knows this host is
                    // alive and reading, and gives a slow PC the time to build the menu (it
                    // took one that was only slow for a stuck one before).
                    if (isShow)
                    {
                        try { Send(Msg(L"got", Number(o, L"id"))); }
                        catch (winrt::hresult_error const&) {}
                    }
                    // JsonObject is agile. Only the UI thread uses it after enqueueing.
                    bool queued = g_ui.TryEnqueue([o = std::move(o), isPrefetch, isShow, isWarm, seq, at]
                    {
                        if (isShow) --g_showsWaiting;
                        // Time waited behind other work on the UI thread (a menu being built,
                        // Settings): logged when noticeable, apart from the build's own phases.
                        double waited = NowMs() - at;
                        if ((isShow || isPrefetch) && waited >= 16)
                            Log(L"%s waited %.1f ms in the UI queue", isShow ? L"show" : L"prefetch", waited);
                        if (isPrefetch && (seq != g_prefetchSeq.load() || g_showsWaiting.load() > 0))
                        {
                            Log(L"prefetch %llu skipped: %s came after it", seq, seq != g_prefetchSeq.load() ? L"a newer one" : L"a show");
                            return;
                        }
                        if (isWarm && g_showsWaiting.load() > 0)
                        {
                            Log(L"warm skipped: a show came after it");
                            return;
                        }
                        HandleSafely(o);
                    });
                    if (!queued && isShow) --g_showsWaiting;
                }
            }
            if (readEv) CloseHandle(readEv);
            Log(L"pipe: core disconnected; host exits");
            g_ui.TryEnqueue([] { EndHost(); });
            winrt::uninit_apartment();
        }

        std::wstring CurrentUserSid()
        {
            HANDLE tok = nullptr; std::wstring s;
            if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) return s;
            BYTE buf[256]; DWORD sz = 0;
            if (GetTokenInformation(tok, TokenUser, buf, sizeof(buf), &sz))
            {
                LPWSTR str = nullptr;
                if (ConvertSidToStringSidW(reinterpret_cast<TOKEN_USER*>(buf)->User.Sid, &str)) { s = str; LocalFree(str); }
            }
            CloseHandle(tok);
            return s;
        }
    }

    void ScheduleRecycleAfterWindow()
    {
        // WinUI windows (Settings, color picker, dialogs) leave committed memory behind after
        // closing (some 100 MB). A quarter of a minute later (opened again before, Settings is there at
        // once), if no host window or menu is open, recycle to a fresh host.
        static winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer after{ nullptr };
        if (!after)
        {
            after = g_ui.CreateTimer();
            after.IsRepeating(false);
            after.Interval(std::chrono::seconds(15));
            after.Tick([](auto&&, auto&&)
                {
                    if (!HostWindowsOpen()) RecycleWhenIdle(L"host window closed 15 s ago (its memory goes with this host)");
                });
        }
        after.Stop();
        after.Start();
    }

    void SettingsClosed()
    {
        Send(Msg(L"settingsClosed", g_settingsOpenId));
        ScheduleRecycleAfterWindow();
    }

    bool StartPipeServer(const std::wstring& pipeName)
    {
        g_ui = winrt::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread();
        // Only the current user (and nobody else, not even administrators) may connect.
        std::wstring sid = CurrentUserSid();
        std::wstring sddl = L"D:P(A;;GA;;;" + sid + L")";
        PSECURITY_DESCRIPTOR sd = nullptr;
        if (sid.empty() || !ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(), SDDL_REVISION_1, &sd, nullptr))
        {
            Log(L"pipe: cannot build security descriptor (%lu)", GetLastError());
            return false;
        }
        SECURITY_ATTRIBUTES sa{ sizeof(sa), sd, FALSE };
        std::wstring path = L"\\\\.\\pipe\\" + pipeName;
        g_pipe = CreateNamedPipeW(path.c_str(), PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                                  PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                                  1, 64 * 1024, 64 * 1024, 0, &sa);
        LocalFree(sd);
        if (g_pipe == INVALID_HANDLE_VALUE) { Log(L"pipe: CreateNamedPipe(%s) failed (%lu)", path.c_str(), GetLastError()); return false; }
        Log(L"pipe: listening on %s", path.c_str());
        // The package scan meanwhile, on a thread of its own (it reads every package's manifest).
        StartPackagedScan(
            [] { g_said[1] = true; PrewarmSoon(); },
            // Extensions installed or removed since the cache: menus built with the old list go.
            []
            {
                ++g_registrationVersion;
                g_prefetched.reset();
                g_prefetchKey.clear();
                if (g_readyBg) { g_readyBg.reset(); BgAheadSoon(100); }
            });
        std::thread(ReaderThread).detach();
        WatchPower();
        return true;
    }
}
