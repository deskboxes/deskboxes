// The settings window: WinUI 3 with a real Mica backdrop, laid out like Windows Settings (pages
// in a navigation pane; cards with a label on the left and the control on the right). Built from a XAML string so theme
// resources follow light/dark; events are wired by element name. All values live in the core;
// every change is sent back at once and applied live on the desktop.

#include "pch.h"
#include "Settings.h"
#include "MenuOpacity.h"
#include "GlassFont.h"
#include "Ipc.h"
#include "Log.h"
#include "Clip.h"
#include <wincodec.h>
#include <algorithm>
#include <cmath>
#include <limits>
#include <list>
#include <dwmapi.h>
#include "AccentKeys.h"
#include "NeutralKeys.h"
#include "WeatherIcons.h"
#include <winrt/Microsoft.UI.Xaml.Automation.h>
#include <winrt/Microsoft.UI.Xaml.Shapes.h>
#include <winrt/Microsoft.UI.Composition.SystemBackdrops.h>
#include <winrt/Windows.Storage.Streams.h>

namespace mux = winrt::Microsoft::UI::Xaml;
namespace muxc = winrt::Microsoft::UI::Xaml::Controls;
using namespace winrt::Windows::Data::Json;

namespace dbx
{
    // Settings or a face (Box settings, the gallery, setup) shown in the window being worked on
    // (`g`, see State): ShowSettings picks the window.
    void ShowIn(winrt::Windows::Data::Json::JsonObject const& data, bool open, std::function<void(winrt::Windows::Data::Json::JsonObject)> send);

    namespace
    {
        struct State
        {
            mux::Window window{ nullptr };
            HWND hwnd = nullptr;
            JsonObject data{ nullptr };
            std::function<void(JsonObject)> send;
            bool wiring = false; // building the content: control events are not user changes
            std::wstring face;               // what this window is for (FaceKey; "": Settings)
            std::wstring page = L"home";    // shown page (navigation tag)
            std::wstring builtPage;          // page of the content now in the window
            // Pages visited before (`back`) and gone back from (`forward`): the mouse's back and
            // forward buttons, Alt+Left and Alt+Right move through them, as in Windows' Settings.
            std::vector<std::wstring> back, forward;
            bool historyMove = false;        // a page switch made by GoBack/GoForward
            std::set<long long> expanded;    // box groups open on the Boxes page
            std::wstring focusExp;           // a group (or card) to bring into view on the next build
            std::set<std::wstring> lookGroups;
            winrt::weak_ref<mux::FrameworkElement> lookRoot;
            std::wstring eventDate;          // the new event's day, from a calendar day's "Add event"
            // A widget's place being looked for: the widget, the words and the places found.
            double placeFor = 0;
            std::wstring placeText;
            std::vector<std::wstring> placeList;
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer placeTimer{ nullptr };
            std::set<std::wstring> openGroups;  // the navigation's groups left open (kGroups ids)
            std::wstring lastSig;            // the data last built, without the download progress
            std::wstring shownXaml;          // the shown page's markup (standalone), see Refresh
            std::wstring stringsSig;         // the strings it was built with (a new language: build anew)
            std::map<std::wstring, std::wstring> strs;  // the strings, escaped for markup (see Str)
            bool strsOk = false;             // `strs` is made from the strings in `data`
            mux::FrameworkElement movedNames{ nullptr };
            bool moved = false;              // cards moved in from another XAML document (see Refresh)
            // The cards of groups opened on the shown page, each a XAML document of its own (a
            // closed group's are not made, see Group and FillGroup): where Find looks after the page.
            std::vector<winrt::weak_ref<mux::FrameworkElement>> lazyRoots;
            // Groups' cards being put in (FillGroup), until which changes are not the user's
            // (0: none); a page made meanwhile bumps `fillGen` and ends the wait.
            int fillPending = 0;
            int fillGen = 0;
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer fillTimer{ nullptr };
            std::vector<winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer> tourTimers;
            // Draft for this opening of Setup. Refreshes from the other window must not
            // discard the choices or apply them to the desktop.
            struct SetupDraft
            {
                std::wstring layout, preset;
                std::set<std::wstring> widgets;
            } setup;
            long long faceWidget = 0;
            long long faceBox = 0;           // the box Box settings shows (round 35)
            long long faceTab = 0;           // and which of its tabs: each has settings of its own
            std::wstring mapXaml;            // Home's map of the boxes as shown (see PutMap)
            std::wstring mapWall;            // and its wallpaper ("path|position|mtime|size"), read into
            mux::Media::ImageBrush mapBrush{ nullptr };  // this
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer dragTimer{ nullptr };  // (tests: DragTest)
            bool changedMeanwhile = false;   // the data changed while a page was being switched (see Update)
            // A page switch waiting for the old page to fade out (kept here: a timer nothing
            // holds is released at once and never ticks).
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer switchTimer{ nullptr };
            mux::FrameworkElement nextPage{ nullptr };  // the page that comes then (see SwitchPage)
            // Finding a setting (the box at the top of the navigation): every page's cards and
            // headings, gathered by building the pages' text once (`indexing`).
            struct Entry { std::wstring page, title, desc; bool isPage = false; std::wstring group, widget; };
            std::vector<Entry> index;
            bool indexing = false;
            std::wstring indexPage;
            std::wstring indexGroup, indexWidget;
            std::vector<Entry> hits;          // the suggestions shown, in their order
            std::wstring findTitle;           // a card to bring into view once its page is shown
            std::wstring findGroup;           // its enclosing lazy group, if any
            int findTries = 0;
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer findTimer{ nullptr };
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer flashTimer{ nullptr };
            std::function<void()> flashEnd;   // gives the outlined card its own border back
            // Cards coming in or going out of the page that is there (see PatchPage, CardsStep).
            struct CardMove
            {
                mux::FrameworkElement card{ nullptr };
                muxc::Panel from{ nullptr };      // going: what it is taken out of then
                bool in = false, tall = false;    // tall: one of a stack, its height moves too
                double height = 0, gap = 0;
                mux::Thickness margin{};
                winrt::Windows::Foundation::IInspectable was[4]{};  // its own Height, MinHeight, Margin, Opacity
            };
            std::vector<CardMove> cardMoves;
            double cardsSince = 0;
            winrt::event_token cardsFrame{};
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer cardsTimer{ nullptr };
            // What left the shown page: its names may still find it (see Find).
            std::vector<winrt::weak_ref<mux::FrameworkElement>> gone;
            // The Undo bar: its time (kept here, as switchTimer) and motion, and what was left of
            // it when the pointer came on it.
            struct UndoBar
            {
                winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer timer{ nullptr };
                mux::Media::Animation::Storyboard slide{ nullptr }, line{ nullptr };
                double left = 0, since = 0;
                bool shown = false, over = false, focused = false;
            } undo;
        };
        // A state for each window: Settings' (the first, always there), and one for each face opened
        // (a box's settings, a widget's, the gallery, setup), known by what it shows (`State::face`).
        // However many are open, none takes another's window. (There was one for all the faces:
        // opening a second widget's settings took over the first one's window.) A closed window's
        // state stays, emptied, for what may still run later with it; a new window has a new one,
        // and all go with this process, soon after the last window closes.
        // `g` is the one being worked on: set from the window a message is for (AimHook), and by
        // Here for what runs later (timers, the queue, layout).
        std::vector<std::unique_ptr<State>> g_states = [] { std::vector<std::unique_ptr<State>> v; v.push_back(std::make_unique<State>()); return v; }();
        State* SettingsState() { return g_states[0].get(); }
        State* g_cur = SettingsState();

        // Something each window has its own of, besides its State.
        template <class T> struct PerWindow
        {
            T start{};
            std::map<State*, T> all;
            PerWindow() = default;
            PerWindow(const wchar_t* s) : start(s) {}
            T& operator()()
            {
                auto it = all.find(g_cur);
                if (it != all.end()) return it->second;
                if constexpr (std::is_copy_constructible_v<T>) return all.emplace(g_cur, start).first->second;
                else return all[g_cur];
            }
        };
#define g (*g_cur)
        // A nested message pump must not redirect an in-progress callback to the
        // other window. The hook supplies a fallback only outside an owned scope.
        unsigned g_stateDepth = 0;
        struct UseState
        {
            State* was;
            explicit UseState(State* s) : was(g_cur) { ++g_stateDepth; g_cur = s; }
            ~UseState() { g_cur = was; --g_stateDepth; }
        };
        // `f`, run later with the window state it was made with.
        template <class F> auto Here(F f)
        {
            return [s = g_cur, f = std::make_shared<F>(std::move(f))](auto&&... a) { UseState u(s); return (*f)(std::forward<decltype(a)>(a)...); };
        }

        // Tests (DBX_SETTINGS_TIMING=1): what took how long is logged.
        bool Timing()
        {
            static const bool on = GetEnvironmentVariableW(L"DBX_SETTINGS_TIMING", nullptr, 0) != 0;
            return on;
        }

        // Stands for a "{" that a text of the user's starts with, until the markup is read
        // (LoadXaml): at the start of an attribute XAML takes it for a markup extension, and the
        // page with it ("{Games" for a box's title) could not be read at all. A noncharacter: no
        // text has it.
        constexpr wchar_t kBrace = L'\xFDD0';

        // `s` with what XML needs escaped. What XML cannot have at all (control characters, half
        // of a surrogate pair) is left out: one in a file's name, and no page could be read.
        std::wstring EscXml(const std::wstring& s)
        {
            std::wstring o;
            o.reserve(s.size());
            for (size_t i = 0; i < s.size(); i++)
            {
                wchar_t c = s[i];
                switch (c)
                {
                case L'&': o += L"&amp;"; break;
                case L'<': o += L"&lt;"; break;
                case L'>': o += L"&gt;"; break;
                case L'"': o += L"&quot;"; break;
                default:
                    if (IS_HIGH_SURROGATE(c) && i + 1 < s.size() && IS_LOW_SURROGATE(s[i + 1])) { o += c; o += s[++i]; }
                    else if ((c >= 0x20 || c == L'\t' || c == L'\n' || c == L'\r') && !(c >= 0xD800 && c <= 0xDFFF) && c < 0xFFFE && c != kBrace) o += c;
                }
            }
            return o;
        }

        // A text that is not ours (a title, a path, what was typed), for markup.
        std::wstring Esc(const std::wstring& s)
        {
            std::wstring o = EscXml(s);
            if (!o.empty() && o[0] == L'{') o[0] = kBrace;
            return o;
        }

        // A window comes and goes with its picture in it (OpenDrawn, and here).
        constexpr UINT_PTR kLeaveTimer = 0x4C56, kStandInTimer = 0x5349;
        constexpr const wchar_t* kLeaving = L"DeskboxesLeaving";
        constexpr const wchar_t* kDrawing = L"DeskboxesDrawing";  // unseen, its first picture not done
        constexpr const wchar_t* kStandIn = L"DeskboxesStandIn";
        constexpr const wchar_t* kOpenedAt = L"DeskboxesOpenedAt";  // (GetTickCount)

        // Whether all of a window can be seen through (0) or none of it (255).
        bool SeenThrough(HWND hwnd, BYTE alpha)
        {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, GetWindowLongPtrW(hwnd, GWL_EXSTYLE) | WS_EX_LAYERED);
            return SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) != 0;
        }

        // Whether anybody clicked or typed since `since` (GetTickCount).
        bool TouchedSince(DWORD since)
        {
            LASTINPUTINFO in{ sizeof(in) };
            return GetLastInputInfo(&in) && static_cast<LONG>(in.dwTime - since) > 0;
        }

        // Puts a window that was asked for in front. Windows refuses that when another process had the last input,
        // and it stayed behind the desktop, unseen: joined to the input of what is in front, it is allowed.
        void ComeForward(HWND hwnd, const wchar_t* when)
        {
            if (IsIconic(hwnd)) ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
            HWND now = GetForegroundWindow();
            if (now == hwnd) return;
            DWORD other = now ? GetWindowThreadProcessId(now, nullptr) : 0, me = GetCurrentThreadId();
            bool joined = other && other != me && AttachThreadInput(me, other, TRUE);
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
            if (joined) AttachThreadInput(me, other, FALSE);
            wchar_t cls[64]{}, left[64]{};
            if (now) GetClassNameW(now, cls, 64);
            now = GetForegroundWindow();
            if (now) GetClassNameW(now, left, 64);
            Log(L"settings: %s, \"%s\" was in front; now %s", when, cls, now == hwnd ? L"they are" : left);
        }

        // Whether any of a window is on the screen for somebody to see: not hidden, minimized, seen through, on
        // another desktop, or under others.
        bool InSight(HWND hwnd)
        {
            RECT r{};
            if (!IsWindowVisible(hwnd) || IsIconic(hwnd) || !GetWindowRect(hwnd, &r)) return false;
            for (int i = 0; i < 25; i++)
            {
                POINT p{ r.left + (r.right - r.left) * (i % 5 * 2 + 1) / 10, r.top + (r.bottom - r.top) * (i / 5 * 2 + 1) / 10 };
                if (HWND at = WindowFromPoint(p); at && GetAncestor(at, GA_ROOT) == hwnd) return true;
            }
            return false;
        }

        // The window itself instead of its stand-in, if it has one (see OpenDrawn).
        void EndStandIn(HWND hwnd)
        {
            KillTimer(hwnd, kStandInTimer);
            HWND standIn = static_cast<HWND>(RemovePropW(hwnd, kStandIn));
            if (!standIn) return;
            BOOL on = TRUE;
            // (Both in one frame: two shadows on each other were a darker one for a moment.)
            MARGINS none{};
            DwmFlush();
            SeenThrough(hwnd, 255);
            DwmExtendFrameIntoClientArea(standIn, &none);
            DwmFlush();
            DwmFlush();
            DwmSetWindowAttribute(standIn, DWMWA_TRANSITIONS_FORCEDISABLED, &on, sizeof(on));
            DestroyWindow(standIn);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & ~WS_EX_LAYERED);
        }

        // Closed at once, WinUI drops the content before the window, and Windows fades out an empty
        // black one. So a visible window is hidden first, which plays the same motion, and closed
        // when that is over (it is hidden then). WinUI crashes when a window is closed before its
        // first picture is done: asked for that early, OpenDrawn closes it then, still unseen.
        LRESULT CALLBACK LeaveProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR id, DWORD_PTR)
        {
            if (msg == WM_CLOSE && IsWindowVisible(hwnd))
            {
                SetPropW(hwnd, kLeaving, reinterpret_cast<HANDLE>(1));
                if (GetPropW(hwnd, kDrawing)) return 0;
                if (GetPropW(hwnd, kStandIn))
                {
                    // (Hidden right after the change, its Mica was black while it faded out.)
                    EndStandIn(hwnd);
                    for (int i = 0; i < 4; ++i) DwmFlush();
                }
                SetTimer(hwnd, kLeaveTimer, 300, nullptr);
                ShowWindow(hwnd, SW_HIDE);
                return 0;
            }
            if (msg == WM_TIMER && wp == kLeaveTimer)
            {
                KillTimer(hwnd, kLeaveTimer);
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                return 0;
            }
            if (msg == WM_TIMER && wp == kStandInTimer)
            {
                EndStandIn(hwnd);
                // (Something took its place meanwhile that nobody clicked on.)
                if (!TouchedSince(static_cast<DWORD>(reinterpret_cast<UINT_PTR>(GetPropW(hwnd, kOpenedAt))))) ComeForward(hwnd, L"open for a moment");
                return 0;
            }
            if (msg == WM_NCDESTROY)
            {
                if (HWND standIn = static_cast<HWND>(RemovePropW(hwnd, kStandIn))) DestroyWindow(standIn);
                RemovePropW(hwnd, kLeaving);
                RemovePropW(hwnd, kDrawing);
                RemovePropW(hwnd, kOpenedAt);
                RemoveWindowSubclass(hwnd, LeaveProc, id);
            }
            return DefSubclassProc(hwnd, msg, wp, lp);
        }

        // What was taken out of a window, kept until WinUI is done with it. A group of the list on
        // the left that is opening goes on being laid out after the list is gone, and reads the
        // NavigationView it was in: let go of at once, that took the whole app down.
        void KeepForNow(winrt::Windows::Foundation::IInspectable const& gone, winrt::Microsoft::UI::Dispatching::DispatcherQueue const& queue)
        {
            if (!gone || !queue) return;
            auto t = queue.CreateTimer();
            t.Interval(std::chrono::seconds(2));
            t.IsRepeating(false);
            // (The timer is held by its own handler until then.)
            t.Tick([t, kept = gone](auto&&, auto&&) mutable { kept = nullptr; t.Stop(); t = nullptr; });
            t.Start();
        }

        // Closes `w` as its close button does (see LeaveProc). It is kept until it is gone: its own
        // variable may hold the next window by then.
        void CloseWindow(mux::Window const& w)
        {
            if (!w) return;
            static std::list<mux::Window> leaving;
            if (std::find(leaving.begin(), leaving.end(), w) == leaving.end())
            {
                leaving.push_back(w);
                w.Closed([](auto const& sender, auto&&)
                    {
                        // (Let go of once its Closed is over.)
                        auto gone = sender.template try_as<mux::Window>();
                        if (gone) KeepForNow(gone.Content(), gone.DispatcherQueue());
                        if (gone) gone.DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [gone] { leaving.remove(gone); });
                    });
            }
            SendMessageW(winrt::Microsoft::UI::GetWindowFromWindowId(w.AppWindow().Id()), WM_CLOSE, 0, 0);
        }

        // Closes `w` at once, without its motion. (By value: its Closed handler lets go of the
        // window's own variable, and it must outlive its Close.)
        void CloseNow(mux::Window w)
        {
            if (w) w.Close();
        }

        // `w` closed once the input being handled is over. Closed from its own handler (Esc, a
        // button pressed with Enter), it was still in use by WinUI, which crashed on the way back.
        void CloseSoon(mux::Window const& w)
        {
            if (w) w.DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::High, [w] { Guarded(L"closing a window", [&] { CloseWindow(w); }); });
        }

        // Esc's text back (for showing it outside XAML markup, and for comparing).
        std::wstring Unesc(std::wstring s)
        {
            std::replace(s.begin(), s.end(), kBrace, L'{');
            const std::pair<const wchar_t*, const wchar_t*> ents[] = { { L"&lt;", L"<" }, { L"&gt;", L">" }, { L"&quot;", L"\"" }, { L"&apos;", L"'" }, { L"&amp;", L"&" } };
            for (auto const& [from, to] : ents)
                for (size_t i = s.find(from); i != std::wstring::npos; i = s.find(from, i + wcslen(to)))
                    s.replace(i, wcslen(from), to);
            return s;
        }

        // The elements of `xaml`; throws when it cannot be read.
        mux::FrameworkElement LoadXaml(std::wstring const& xaml)
        {
            std::wstring x;
            x.reserve(xaml.size() + 16);
            for (size_t i = 0; i < xaml.size(); i++)
            {
                if (xaml[i] != kBrace) { x += xaml[i]; continue; }
                // ("{}" before it: what follows is no markup extension.)
                bool starts = i > 1 && xaml[i - 1] == L'"' && xaml[i - 2] == L'=';
                x += starts ? L"{}{" : L"{";
            }
            return mux::Markup::XamlReader::Load(x).as<mux::FrameworkElement>();
        }

        // A string of the core's table, escaped for markup. Read out of the JSON once per table (a
        // page asks for a hundred; the search index for every page's).
        std::wstring Str(const wchar_t* key)
        {
            if (!g.strsOk)
            {
                g.strs.clear();
                for (auto const& kv : g.data.GetNamedObject(L"strings", JsonObject()))
                    if (kv.Value().ValueType() == JsonValueType::String)
                        g.strs.emplace(kv.Key().c_str(), EscXml(std::wstring(kv.Value().GetString().c_str())));  // (no text of ours starts with a "{" but one Fill fills in)
                g.strsOk = true;
            }
            auto it = g.strs.find(key);
            return it != g.strs.end() ? it->second : Esc(key);
        }

        std::wstring Num(double v)
        {
            wchar_t b[32]; swprintf_s(b, L"%g", v); return b;
        }

        // ------------------------------------------------------------ shared pieces
        // Every page is made of these (docs/SETTINGS-DESIGN.md). Sizes are in DIPs.
        constexpr int kCtlW = 260;       // a list, a text field; a slider and its value together

        // A card of a setting gives its controls the card's title as their name (and its
        // description as their help text), for Narrator.
        std::wstring NameControls(std::wstring x, const std::wstring& title, const std::wstring& help)
        {
            for (const wchar_t* tag : { L"<ToggleSwitch ", L"<ComboBox ", L"<Slider ", L"<TextBox ", L"<NumberBox ", L"<AutoSuggestBox " })
                for (size_t i = x.find(tag); i != std::wstring::npos; i = x.find(tag, i + 1))
                {
                    std::wstring el = x.substr(i, x.find(L'>', i) - i), add;
                    if (el.find(L"AutomationProperties.Name") == std::wstring::npos) add += L"AutomationProperties.Name=\"" + title + L"\" ";
                    if (!help.empty()) add += L"AutomationProperties.HelpText=\"" + help + L"\" ";
                    x.insert(i + wcslen(tag), add);
                }
            for (size_t i = x.find(L"<Button "); i != std::wstring::npos; i = x.find(L"<Button ", i + 1))
                if (x.substr(i, x.find(L'>', i) - i).find(L"AutomationProperties.") == std::wstring::npos)
                    x.insert(i + 8, L"AutomationProperties.HelpText=\"" + title + L"\" ");
            return x;
        }

        // A setting another one locks stays in its place, grayed out, and says what it needs. While a
        // `Need` with `locked` lives, the cards made are such; of several the outermost says why.
        std::wstring g_need;
        struct Need
        {
            std::wstring was = g_need;
            Need(bool locked, const std::wstring& why) { if (locked && g_need.empty()) g_need = why; }
            ~Need() { g_need = was; }
            Need(Need const&) = delete;
        };
        std::wstring Fill(std::wstring s, const wchar_t* k, const std::wstring& v);
        // What it needs: another setting (`x`, its title's key) on, off, at `v`, not at `v`, above
        // nothing, below all. `page`: the page that one is on, where it is another.
        std::wstring NeedOn(const wchar_t* x, const wchar_t* page = nullptr) { return Fill(Fill(Str(page ? L"needOnAt" : L"needOn"), L"{x}", Str(x)), L"{p}", page ? Str(page) : L""); }
        std::wstring NeedOff(const wchar_t* x, const wchar_t* page = nullptr) { return Fill(Fill(Str(page ? L"needOffAt" : L"needOff"), L"{x}", Str(x)), L"{p}", page ? Str(page) : L""); }
        std::wstring NeedPick(const wchar_t* x, const std::wstring& v) { return Fill(Fill(Str(L"needPick"), L"{x}", Str(x)), L"{v}", v); }
        std::wstring NeedNot(const wchar_t* x, const std::wstring& v) { return Fill(Fill(Str(L"needNot"), L"{x}", Str(x)), L"{v}", v); }
        std::wstring NeedAbove(const wchar_t* x) { return Fill(Str(L"needAbove"), L"{x}", Str(x)); }
        std::wstring NeedBelow(const wchar_t* x) { return Fill(Str(L"needBelow"), L"{x}", Str(x)); }
        std::wstring Either(const std::wstring& a, const std::wstring& b) { return Fill(Fill(Str(L"needOr"), L"{a}", a), L"{b}", b); }

        // One settings card: optional glyph, title and description on the left, control right (on
        // a narrow page a wide control goes under the text, see Reflow).
        // `glyph`: a glyph, or markup of its own (a service's logo: `Logo`).
        // `descName`: the description's name, so a new one is set in place (see SyncValues).
        std::wstring Card(const std::wstring& glyph, const std::wstring& title, const std::wstring& desc, const std::wstring& control, const std::wstring& descName = L"")
        {
            if (g.indexing) g.index.push_back({ g.indexPage, Unesc(title), Unesc(desc), false, g.indexGroup, g.indexWidget });
            bool wide = false;
            for (const wchar_t* tag : { L"<ComboBox ", L"<Slider ", L"<TextBox ", L"<AutoSuggestBox ", L"<NumberBox " }) wide |= control.find(tag) != std::wstring::npos;
            size_t buttons = 0;
            for (size_t i = control.find(L"<Button "); i != std::wstring::npos; i = control.find(L"<Button ", i + 1)) buttons++;
            std::wstring x = L"<Border Style=\"{StaticResource DbxCardStyle}\"><Grid" + std::wstring(wide || buttons > 2 ? L" Tag=\"CardW\"" : control.find(L" MinWidth=\"120\"") != std::wstring::npos ? L" Tag=\"CardB\"" : L"") +
                             L" ColumnSpacing=\"16\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                             L"<Grid.RowDefinitions><RowDefinition Height=\"*\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>";
            const bool locked = !g_need.empty();
            const std::wstring gray = locked ? L" Foreground=\"{ThemeResource TextFillColorDisabledBrush}\"" : L"";
            if (glyph.starts_with(L"<")) x += glyph;
            else if (!glyph.empty()) x += L"<FontIcon Glyph=\"" + glyph + L"\" FontSize=\"20\" Margin=\"2,0,4,0\" VerticalAlignment=\"Center\"" + gray + L"/>";
            x += L"<StackPanel Grid.Column=\"1\" VerticalAlignment=\"Center\"><TextBlock Text=\"" + title + L"\" TextWrapping=\"Wrap\"" + gray + L"/>";
            if (!desc.empty() || !descName.empty())
                x += L"<TextBlock" + (descName.empty() ? std::wstring() : L" x:Name=\"" + descName + L"\"") + L" Text=\"" + desc + L"\" Style=\"{StaticResource DbxCaptionTextStyle}\"" + gray + L"/>";
            if (locked)
                x += L"<Grid ColumnSpacing=\"6\" Margin=\"0,2,0,0\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition/></Grid.ColumnDefinitions>"
                     L"<FontIcon Glyph=\"&#xE72E;\" FontSize=\"12\" Margin=\"0,2,0,0\" VerticalAlignment=\"Top\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/>"
                     L"<TextBlock Grid.Column=\"1\" Text=\"" + g_need + L"\" Style=\"{StaticResource DbxCaptionTextStyle}\"/></Grid>";
            auto named = NameControls(control, title, locked ? g_need : descName.empty() ? desc : std::wstring());
            // (A disabled holder turns off all that is in it, whatever it is made of.)
            if (locked && !named.empty())
                named = L"<ContentControl IsEnabled=\"False\" IsTabStop=\"False\"" + gray + L">" + named + L"</ContentControl>";
            x += L"</StackPanel><Grid Grid.Column=\"2\" VerticalAlignment=\"Center\" HorizontalAlignment=\"Right\">" + named + L"</Grid></Grid></Border>";
            return x;
        }

        enum class Ai { Claude, Codex, Antigravity };

        // An AI service's own logo as a card's icon, as large as a glyph. (The shapes the widget draws,
        // `CLAUDE_LOGO` and `CODEX_CLOUD` in widgets/ai.rs, each number apart for XAML's reader.)
        std::wstring Logo(Ai service)
        {
            const std::wstring place = L" Width=\"20\" Height=\"20\" Margin=\"2,0,4,0\" VerticalAlignment=\"Center\" AutomationProperties.AccessibilityView=\"Raw\"" + std::wstring(g_need.empty() ? L"" : L" Opacity=\"0.4\"") + L">";
            // (A picture, read at the size it is shown: `ANTIGRAVITY_LOGO`.)
            if (service == Ai::Antigravity)
                return L"<Image" + place + L"<Image.Source><BitmapImage UriSource=\"ms-appx:///settings/icons/antigravity.png\" DecodePixelType=\"Logical\" DecodePixelWidth=\"20\"/></Image.Source></Image>";
            const std::wstring at = L"<Viewbox" + place;
            if (service == Ai::Claude)
                return at + L"<Canvas Width=\"24\" Height=\"24\"><Path Fill=\"#D97757\" Data=\"F1 m4.7144 15.9555 4.7174 -2.6471 .079 -.2307 -.079 -.1275h-.2307l-.7893 -.0486 -2.6956 -.0729 -2.3375 -.0971 -2.2646 -.1214 -.5707 -.1215 -.5343 -.7042 .0546 -.3522 .4797 -.3218 .686 .0608 1.5179 .1032 2.2767 .1578 1.6514 .0972 2.4468 .255h.3886l.0546 -.1579 -.1336 -.0971 -.1032 -.0972L6.973 9.8356l-2.55 -1.6879 -1.3356 -.9714 -.7225 -.4918 -.3643 -.4614 -.1578 -1.0078 .6557 -.7225 .8803 .0607 .2246 .0607 .8925 .686 1.9064 1.4754 2.4893 1.8336 .3643 .3035 .1457 -.1032 .0182 -.0728 -.164 -.2733 -1.3539 -2.4467 -1.445 -2.4893 -.6435 -1.032 -.17 -.6194c-.0607 -.255 -.1032 -.4674 -.1032 -.7285L6.287 .1335 6.6997 0l.9957 .1336 .419 .3642 .6192 1.4147 1.0018 2.2282 1.5543 3.0296 .4553 .8985 .2429 .8318 .091 .255h.1579v-.1457l.1275 -1.706 .2368 -2.0947 .2307 -2.6957 .0789 -.7589 .3764 -.9107 .7468 -.4918 .5828 .2793 .4797 .686 -.0668 .4433 -.2853 1.8517 -.5586 2.9021 -.3643 1.9429h.2125l.2429 -.2429 .9835 -1.3053 1.6514 -2.0643 .7286 -.8196 .85 -.9046 .5464 -.4311h1.0321l.759 1.1293 -.34 1.1657 -1.0625 1.3478 -.8804 1.1414 -1.2628 1.7 -.7893 1.36 .0729 .1093 .1882 -.0183 2.8535 -.607 1.5421 -.2794 1.8396 -.3157 .8318 .3886 .091 .3946 -.3278 .8075 -1.967 .4857 -2.3072 .4614 -3.4364 .8136 -.0425 .0304 .0486 .0607 1.5482 .1457 .6618 .0364h1.621l3.0175 .2247 .7892 .522 .4736 .6376 -.079 .4857 -1.2142 .6193 -1.6393 -.3886 -3.825 -.9107 -1.3113 -.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314 .1275 .5768 -.3218 .4554 -.34 -.0486 -2.2039 -1.6575 -.85 -.7468 -1.9246 -1.621h-.1275v.17l.4432 .6496 2.3436 3.5214 .1214 1.0807 -.17 .3521 -.6071 .2125 -.6679 -.1214 -1.3721 -1.9246L14.38 17.959l-1.1414 -1.9428 -.1397 .079 -.674 7.2552 -.3156 .3703 -.7286 .2793 -.6071 -.4614 -.3218 -.7468 .3218 -1.4753 .3886 -1.9246 .3157 -1.53 .2853 -1.9004 .17 -.6314 -.0121 -.0425 -.1397 .0182 -1.4328 1.9672 -2.1796 2.9446 -1.7243 1.8456 -.4128 .164 -.7164 -.3704 .0667 -.6618 .4008 -.5889 2.386 -3.0357 1.4389 -1.882 .929 -1.0868 -.0062 -.1579h-.0546l-6.3385 4.1164 -1.1293 .1457 -.4857 -.4554 .0608 -.7467 .2307 -.2429 1.9064 -1.3114Z\"/></Canvas></Viewbox>";
            return at + L"<Canvas Width=\"18\" Height=\"18\"><Canvas Canvas.Left=\"-3\" Canvas.Top=\"-3\"><Path Data=\"F1 M9.064 3.344a4.6 4.6 0 0 1 2.285 -.312q1.5 .173 2.673 1.275 .016 .015 .037 .021a.1 .1 0 0 0 .043 0 4.55 4.55 0 0 1 3.046 .275l.047 .022 .116 .057a4.58 4.58 0 0 1 2.188 2.399q.313 .765 .315 1.595a4.2 4.2 0 0 1 -.134 1.223 .12 .12 0 0 0 .03 .115q.89 .91 1.183 2.17 .433 2.138 -.887 3.854l-.136 .166a4.55 4.55 0 0 1 -2.201 1.388 .12 .12 0 0 0 -.081 .076c-.191 .551 -.383 1.023 -.74 1.494 -.9 1.187 -2.222 1.846 -3.711 1.838q-1.78 -.009 -3.157 -1.302a.11 .11 0 0 0 -.105 -.024c-.388 .125 -.78 .143 -1.204 .138a4.44 4.44 0 0 1 -1.945 -.466 4.54 4.54 0 0 1 -1.61 -1.335c-.152 -.202 -.303 -.392 -.414 -.617a6 6 0 0 1 -.37 -.961 4.6 4.6 0 0 1 -.014 -2.298 .1 .1 0 0 0 .006 -.056 .1 .1 0 0 0 -.027 -.048 4.5 4.5 0 0 1 -1.034 -1.651 3.9 3.9 0 0 1 -.251 -1.192 5.2 5.2 0 0 1 .141 -1.6Q3.659 7.92 5.086 6.97q.318 -.212 .601 -.33a6 6 0 0 1 .646 -.227 .1 .1 0 0 0 .065 -.066 4.5 4.5 0 0 1 .829 -1.615 4.54 4.54 0 0 1 1.837 -1.388z\"><Path.Fill>"
                        L"<LinearGradientBrush StartPoint=\"0,0\" EndPoint=\"0,1\"><GradientStop Color=\"#B1A7FF\"/><GradientStop Color=\"#7A9DFF\" Offset=\"0.5\"/><GradientStop Color=\"#3941FF\" Offset=\"1\"/></LinearGradientBrush>"
                        L"</Path.Fill></Path><Path Fill=\"White\" Data=\"F1 M12.546 13.909a.637 .637 0 0 0 0 1.272h3.636a.637 .637 0 1 0 0 -1.272zM8.462 9.23a.637 .637 0 0 0 -1.106 .631l1.272 2.224 -1.266 2.136a.636 .636 0 1 0 1.095 .649l1.454 -2.455a.64 .64 0 0 0 .005 -.64z\"/></Canvas></Canvas></Viewbox>";
        }

        // A weather's icon (as `kWeathers`) as a card's. (Drawn with a margin, a glyph has none: larger by it.)
        std::wstring WeatherIcon(size_t weather)
        {
            return L"<Path Width=\"20\" Height=\"20\" Margin=\"2,0,4,0\" VerticalAlignment=\"Center\" AutomationProperties.AccessibilityView=\"Raw\" Fill=\"{ThemeResource TextFillColorPrimaryBrush}\" Data=\"" + std::wstring(kWeatherIcons[weather]) + L"\"><Path.RenderTransform><ScaleTransform ScaleX=\"1.25\" ScaleY=\"1.25\" CenterX=\"10\" CenterY=\"10\"/></Path.RenderTransform></Path>";
        }

        std::wstring Section(const std::wstring& title)
        {
            if (g.indexing) g.index.push_back({ g.indexPage, Unesc(title), L"", false, g.indexGroup, g.indexWidget });
            return L"<TextBlock Text=\"" + title + L"\" Style=\"{StaticResource DbxSectionTextStyle}\" AutomationProperties.HeadingLevel=\"Level2\"/>";
        }

        std::wstring Sel(bool on) { return on ? L" IsSelected=\"True\"" : L""; }

        // A list's row. (A long one ends in an ellipsis, with the whole text as its tooltip.)
        std::wstring Opt(const std::wstring& tag, const std::wstring& text, bool sel)
        {
            if (text.size() <= 30) return L"<ComboBoxItem Tag=\"" + tag + L"\"" + Sel(sel) + L" Content=\"" + text + L"\"/>";
            return L"<ComboBoxItem Tag=\"" + tag + L"\"" + Sel(sel) + L" AutomationProperties.Name=\"" + text + L"\" ToolTipService.ToolTip=\"" + text +
                   L"\"><TextBlock Text=\"" + text + L"\" TextTrimming=\"CharacterEllipsis\"/></ComboBoxItem>";
        }

        std::wstring ComboOf(const std::wstring& name, const std::wstring& items, bool enabled = true)
        {
            return L"<ComboBox x:Name=\"" + name + L"\" Width=\"" + std::to_wstring(kCtlW) + L"\" HorizontalAlignment=\"Right\"" +
                   (enabled ? L"" : L" IsEnabled=\"False\"") + L">" + items + L"</ComboBox>";
        }

        // A list of (tag, text) choices, `cur` picked.
        std::wstring Combo(const std::wstring& name, const std::wstring& cur, std::initializer_list<std::pair<const wchar_t*, std::wstring>> items, bool enabled = true)
        {
            std::wstring x;
            for (auto const& [tag, text] : items) x += Opt(tag, text, cur == tag);
            return ComboOf(name, x, enabled);
        }

        std::wstring TextField(const std::wstring& name, const std::wstring& text, const std::wstring& hint = L"")
        {
            return L"<TextBox x:Name=\"" + name + L"\" Text=\"" + text + L"\" Width=\"" + std::to_wstring(kCtlW) + L"\"" + (hint.empty() ? std::wstring() : L" PlaceholderText=\"" + hint + L"\"") + L"/>";
        }

        std::wstring Btn(const std::wstring& name, const std::wstring& text, bool enabled = true, bool accent = false)
        {
            return L"<Button x:Name=\"" + name + L"\" Content=\"" + text + L"\" MinWidth=\"120\"" + (accent ? L" Style=\"{StaticResource AccentButtonStyle}\"" : L"") + (enabled ? L"" : L" IsEnabled=\"False\"") + L"/>";
        }

        // A button that adds something, under the list it adds to.
        std::wstring AddButton(const std::wstring& name, const std::wstring& text, bool enabled = true)
        {
            return L"<Button x:Name=\"" + name + L"\" Margin=\"0,4,0,0\" AutomationProperties.Name=\"" + text + L"\"" + (enabled ? L"" : L" IsEnabled=\"False\"") +
                   L"><StackPanel Orientation=\"Horizontal\" Spacing=\"8\"><FontIcon Glyph=\"&#xE710;\" FontSize=\"14\"/><TextBlock Text=\"" + text + L"\"/></StackPanel></Button>";
        }

        std::wstring Caption(const std::wstring& text, const wchar_t* margin = L"1,4,0,0")
        {
            return L"<TextBlock Text=\"" + text + L"\" Style=\"{StaticResource DbxCaptionTextStyle}\" Margin=\"" + margin + L"\"/>";
        }

        // The window colors set by hand (model.rs WINDOW_ROLES).
        constexpr const wchar_t* kWindowRoles[] = { L"bg", L"text", L"subtext", L"hover", L"separator", L"card", L"check" };

        // A color's row in a list, with its swatch.
        struct Swatch { std::wstring tag, mark, text; };
        std::wstring Dot(const std::wstring& fill) { return L"<Ellipse Width=\"14\" Height=\"14\" Fill=\"" + fill + L"\" Stroke=\"{ThemeResource ControlStrongStrokeColorDefaultBrush}\" StrokeThickness=\"1\"/>"; }

        // A palette's own name for a color ("green", "surface2") as people read it, escaped.
        std::wstring PaletteColor(const std::wstring& id)
        {
            auto known = [](const std::wstring& name)
            {
                std::wstring key = L"pc_" + name, text = Str(key.c_str());
                return text == Esc(key) ? std::wstring() : text;
            };
            if (auto text = known(id); !text.empty()) return text;
            size_t n = id.find_last_not_of(L"0123456789") + 1;
            if (n > 0 && n < id.size())
                if (auto text = known(id.substr(0, n)); !text.empty()) return text + L" " + id.substr(n);
            auto label = Esc(id);
            if (!label.empty()) label[0] = (wchar_t)towupper(label[0]);
            return label;
        }

        std::wstring Mark(const wchar_t* glyph) { return L"<FontIcon Glyph=\"" + std::wstring(glyph) + L"\" FontSize=\"14\"/>"; }

        std::wstring SwatchItem(Swatch const& s, bool selected)
        {
            return L"<ComboBoxItem Tag=\"" + s.tag + L"\"" + Sel(selected) + L" AutomationProperties.Name=\"" + s.text + L"\"" + (s.text.size() > 26 ? L" ToolTipService.ToolTip=\"" + s.text + L"\"" : std::wstring()) +
                     L"><Grid ColumnSpacing=\"10\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>" + s.mark + L"<TextBlock Grid.Column=\"1\" Text=\"" + s.text + L"\" TextTrimming=\"CharacterEllipsis\"/></Grid></ComboBoxItem>";
        }

        std::wstring PaletteDots(JsonObject const& roles)
        {
            std::wstring bg = roles.GetNamedString(L"bg", L"").c_str(), text = roles.GetNamedString(L"text", L"").c_str();
            std::wstring accent = roles.GetNamedString(L"check", L"").c_str();
            if (bg.size() != 7 || text.size() != 7) return Mark(L"&#xE790;");
            if (accent.size() != 7) accent = text;
            return L"<StackPanel Orientation=\"Horizontal\" Spacing=\"2\">" + Dot(bg) + Dot(text) + Dot(accent) + L"</StackPanel>";
        }

        void AddBright(std::vector<Swatch>& v);
        // The accent beside a palette: the palette's own until another is chosen (`palette` false: with
        // Windows' colors, Windows' own); Windows'; the palette's others, or where it has none any color.
        std::wstring AccentCard(const std::wstring& name, const std::wstring& desc, JsonArray const& accents, const std::wstring& cur, bool palette)
        {
            std::vector<Swatch> v;
            auto pair = [&](uint32_t i) { return accents.GetArrayAt(i); };
            if (palette) v.push_back({ L"", accents.Size() ? Dot(pair(0).GetStringAt(1).c_str()) : Mark(L"&#xE790;"), Str(L"winFromScheme") });
            v.push_back({ palette ? L"windows" : L"", Mark(L"&#xE770;"), Str(L"winAccentAuto") });
            for (uint32_t i = 0; i < accents.Size(); i++)
                v.push_back({ pair(i).GetStringAt(0).c_str(), Dot(pair(i).GetStringAt(1).c_str()), PaletteColor(pair(i).GetStringAt(0).c_str()) });
            if (!accents.Size()) AddBright(v);
            std::wstring items;
            bool known = false;
            for (auto const& s : v)
            {
                const bool is = _wcsicmp(s.tag.c_str(), cur.c_str()) == 0;
                known |= is;
                items += SwatchItem(s, is);
            }
            if (!known && cur.size() == 7) items += SwatchItem({ cur, Dot(cur), cur }, true);
            return Card(L"&#xE790;", Str(L"menuAccent"), desc, ComboOf(name, items));
        }

        std::wstring PaletteItems(const std::wstring& current, bool includeWindows = false)
        {
            std::wstring x;
            for (auto const& v : g.data.GetNamedObject(L"menu", JsonObject()).GetNamedArray(L"palettes", JsonArray()))
            {
                auto p = v.GetObject();
                std::wstring id = p.GetNamedString(L"id", L"").c_str();
                if (id.empty() || (!includeWindows && id == L"windows")) continue;
                x += SwatchItem({ id, PaletteDots(p.GetNamedObject(L"roles", JsonObject())), Str((L"mpal_" + id).c_str()) }, current == id);
            }
            return x;
        }

        // A color: the rows, then any color ("custom"); the picker's button, left of the list, is
        // shown while that is picked (see WireColor).
        std::wstring ColorField(const std::wstring& name, const std::wstring& cur, std::vector<Swatch> const& rows)
        {
            std::wstring x;
            bool known = !cur.empty() && cur[0] != L'#';
            for (auto const& s : rows)
            {
                bool sel = _wcsicmp(s.tag.c_str(), cur.c_str()) == 0;
                known |= sel;
                x += SwatchItem(s, sel);
            }
            // (None of them, nor one chosen yet: not an empty box.)
            x += SwatchItem({ L"custom", Mark(L"&#xE790;"), Str(L"selCustom") }, !known);
            return L"<Grid ColumnSpacing=\"8\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"32\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions><Button x:Name=\"" + name +
                   L"Btn\" Padding=\"0\" Width=\"32\" Height=\"32\" Visibility=\"Collapsed\" ToolTipService.ToolTip=\"" + Str(L"selPick") + L"\" AutomationProperties.Name=\"" + Str(L"selPick") +
                   L"\"><Border x:Name=\"" + name + L"Sw\" Width=\"18\" Height=\"18\" CornerRadius=\"4\"/></Button><Grid Grid.Column=\"1\">" + ComboOf(name, x) + L"</Grid></Grid>";
        }

        // The boxes' colors, as rows.
        std::vector<Swatch> BoxSwatches()
        {
            std::vector<Swatch> v;
            for (auto const& c : g.data.GetNamedArray(L"colors", JsonArray()))
            {
                auto o = c.GetObject();
                std::wstring rgb = o.GetNamedString(L"rgb").c_str();
                v.push_back({ rgb, Dot(rgb), Esc(std::wstring(o.GetNamedString(L"name").c_str())) });
            }
            return v;
        }

        // Bright colors that read on glass and wallpaper (texts, accents, marks).
        void AddBright(std::vector<Swatch>& v)
        {
            static const std::pair<const wchar_t*, const wchar_t*> kColors[] = {
                { L"#FFFFFF", L"tcWhite" }, { L"#000000", L"tcBlack" }, { L"#FFF1D6", L"tcCream" }, { L"#8CCBFF", L"tcSky" }, { L"#7FE8C0", L"tcMint" },
                { L"#FFE066", L"tcLemon" }, { L"#FFB38A", L"tcPeach" }, { L"#FF7B72", L"tcCoral" }, { L"#FF9ACB", L"tcRose" }, { L"#C9A8FF", L"tcLilac" } };
            for (auto const& [rgb, key] : kColors) v.push_back({ rgb, Dot(rgb), Str(key) });
        }

        Swatch AutoSwatch() { return { L"", Mark(L"&#xE790;"), Str(L"colorAuto") }; }

        // A box's color: Automatic, then the box colors.
        std::wstring ColorBox(const std::wstring& name, const std::wstring& current)
        {
            auto v = BoxSwatches();
            v.insert(v.begin(), AutoSwatch());
            return ColorField(name, current, v);
        }

        // A text or accent color: Automatic, then the bright colors.
        std::wstring PaletteBox(const std::wstring& name, const std::wstring& current)
        {
            std::vector<Swatch> v{ AutoSwatch() };
            AddBright(v);
            return ColorField(name, current, v);
        }

        std::wstring AccentRgb();
        // The icon beside a widget's name: for all widgets, or one ("" as all of them).
        std::wstring IconColorBox(const std::wstring& name, const std::wstring& cur, bool one)
        {
            std::vector<Swatch> v;
            if (one) v.push_back({ L"", Mark(L"&#xE8EE;"), Str(L"wSideLikeBoxes") });
            v.push_back({ one ? L"text" : L"", Mark(L"&#xE8D2;"), Str(L"wIconText") });
            v.push_back({ L"accent", Dot(L"#" + AccentRgb()), Str(L"winAccentAuto") });
            v.push_back({ L"bg", Mark(L"&#xE771;"), Str(L"wIconBg") });
            AddBright(v);
            return ColorField(name, cur, v);
        }

        // Tint choices: for all boxes ("" = none) or one box ("" = as all boxes, "off" = none).
        std::wstring TintBox(const std::wstring& name, const std::wstring& cur, bool perBox)
        {
            std::vector<Swatch> v;
            if (perBox) v.push_back({ L"", Mark(L"&#xE8EE;"), Str(L"tintAll") });
            v.push_back({ perBox ? L"off" : L"", Mark(L"&#xE738;"), Str(L"tintNone") });
            v.push_back({ L"box", Mark(L"&#xE8A9;"), Str(L"tintBox") });
            for (auto& c : BoxSwatches()) v.push_back(c);
            return ColorField(name, cur, v);
        }

        // The selection's colors: gray, the accent, the box's, the bright ones.
        std::wstring SelColorBox(const std::wstring& name, const std::wstring& cur, bool same)
        {
            std::vector<Swatch> v;
            if (same) v.push_back({ L"same", Mark(L"&#xE8EE;"), Str(L"selSame") });
            v.push_back({ L"accent", Dot(L"{ThemeResource SystemAccentColor}"), Str(L"outlineAccent") });
            v.push_back({ L"box", Mark(L"&#xE8A9;"), Str(L"tintBox") });
            // White, gray (the default), black, then the colors.
            size_t at = v.size();
            AddBright(v);
            v.insert(v.begin() + at + 1, { L"", Dot(L"#FF9A9A9A"), Str(L"selGray") });
            return ColorField(name, cur, v);
        }

        // A number: a reset button (shown while it is not the default), the value with its unit
        // ("60%", "8 px") and a slider. What is in the label and the default is kept out of the
        // markup (as is whether it can be used), so a drag never makes the cards anew (see
        // Refresh). Wired by OnSlider.
        struct NumInfo { double def = 0; std::wstring unit; bool enabled = true; };
        PerWindow<std::map<std::wstring, NumInfo>> g_nums_;
#define g_nums g_nums_()
        std::wstring NumSlider(const std::wstring& name, double value, double mn, double mx, double step, const wchar_t* unit, double def, bool enabled = true)
        {
            enabled = enabled && g_need.empty();
            g_nums[name] = { def, unit, enabled };
            return L"<Grid x:Name=\"" + name + L"Row\" ColumnSpacing=\"8\" Width=\"" + std::to_wstring(kCtlW + 40) + L"\" HorizontalAlignment=\"Right\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"32\"/><ColumnDefinition Width=\"48\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                   L"<Button Style=\"{StaticResource DbxIconButtonStyle}\" Visibility=\"Collapsed\" ToolTipService.ToolTip=\"" + Str(L"resetDefault") + L"\" AutomationProperties.Name=\"" + Str(L"resetDefault") +
                   L"\"><FontIcon Glyph=\"&#xE777;\" FontSize=\"14\"/></Button>"
                   L"<TextBlock Grid.Column=\"1\" VerticalAlignment=\"Center\" TextAlignment=\"Right\" AutomationProperties.AccessibilityView=\"Raw\"/>"
                   L"<Slider x:Name=\"" + name + L"\" Grid.Column=\"2\" Minimum=\"" + Num(mn) + L"\" Maximum=\"" + Num(mx) + L"\" StepFrequency=\"" + Num(step) + L"\" SmallChange=\"" + Num(step) +
                   L"\" SnapsTo=\"StepValues\" IsThumbToolTipEnabled=\"False\" VerticalAlignment=\"Center\" Value=\"" + Num(value) + L"\"/></Grid>";
        }

        // A share (0..1) as a slider of percents.
        std::wstring Percent(const std::wstring& name, double share, double def, double mn = 0, double mx = 100, double step = 5, bool enabled = true)
        {
            return NumSlider(name, std::round(share * 100.0), mn, mx, step, L"%", std::round(def * 100.0), enabled);
        }

        // A setting's default ("defaults" in the data, from the core).
        double Def(const wchar_t* group, const wchar_t* key, double fallback)
        {
            return g.data.GetNamedObject(L"defaults", JsonObject()).GetNamedObject(group, JsonObject()).GetNamedNumber(key, fallback);
        }

        // The three style cards (color, transparency, blur) for the default style or one box;
        // `def` is the style the sliders' reset goes to.
        std::wstring StyleCards(const std::wstring& prefix, JsonObject const& st, JsonObject const& def, bool showColor = true, bool showBlur = true, const std::wstring& colorNeeds = L"", bool showOpacity = true, const std::wstring& colorDesc = L"")
        {
            const double opacity = st.GetNamedNumber(L"opacity", 0.6);
            auto color = [&] { Need need(!colorNeeds.empty(), colorNeeds); return Card(L"&#xE790;", Str(L"color"), colorDesc, ColorBox(prefix + L"Color", st.GetNamedString(L"color", L"").c_str())); };
            auto blur = [&]
            {
                Need need(opacity >= 1, NeedAbove(L"transparency"));
                return Card(L"&#xE8B9;", Str(L"blur"), L"", NumSlider(prefix + L"Blur", st.GetNamedNumber(L"blur", 60), 0, 80, 5, L"px", def.GetNamedNumber(L"blur", 60)));
            };
            return (showColor ? color() : std::wstring{}) +
                   (showOpacity ? Card(L"&#xE81E;", Str(L"transparency"), L"", Percent(prefix + L"Opacity", 1.0 - opacity, 1.0 - def.GetNamedNumber(L"opacity", 0.6))) : std::wstring{}) +
                   (showBlur ? blur() : std::wstring{});
        }

        // The weathers that can each have a look of their own (`REAL` in widgets/weather.rs).
        constexpr const wchar_t* kWeathers[] = { L"lookClear", L"lookPartly", L"lookCloudy", L"lookFog", L"lookDrizzle", L"lookRain", L"lookSnow", L"lookStorm" };

        // Windows' own Mica or Acrylic, or glass of the user's transparency and blur. `own`: whether there are
        // sliders for that here (else it is only listed while it is that).
        std::wstring MaterialCard(const std::wstring& name, const std::wstring& now, bool own = true, const wchar_t* desc = L"materialDesc")
        {
            std::wstring x = Opt(L"mica", Str(L"preset_mica"), now == L"mica") + Opt(L"acrylic", Str(L"preset_acrylic"), now == L"acrylic") + Opt(L"liquid", Str(L"preset_liquid"), now == L"liquid");
            if (own || now == L"custom") x += Opt(L"custom", Str(L"materialOwn"), now == L"custom");
            return Card(L"&#xE81E;", Str(L"material"), Str(desc), ComboOf(name, x));
        }

        // Glass from clear to frosted: the other way round than "clear", and without steps.
        std::wstring FrostSlider(const std::wstring& name, double clear, double def)
        {
            auto end = [](const wchar_t* key, const wchar_t* at) { return L"<TextBlock Text=\"" + Str(key) + L"\" HorizontalAlignment=\"" + at + L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" AutomationProperties.AccessibilityView=\"Raw\"/>"; };
            return L"<StackPanel HorizontalAlignment=\"Right\">" + Percent(name, 1 - clear, 1 - def, 0, 100, 1) +
                   L"<Grid Margin=\"96,-6,0,0\">" + end(L"frostClear", L"Left") + end(L"frostFull", L"Right") + L"</Grid></StackPanel>";
        }

        // How much of the wallpaper Mica or Acrylic lets through (`o`: which one it is, "clear", "clearDef"), or
        // how frosted Glass is (`name` + "Frost"). Glass of one's own has its cards from `StyleCards`.
        // One extra stop on Mica's existing slider, not a stored percentage. Reset returns
        // here; a saved manual value, even exactly 50%, keeps its original appearance.
        constexpr int kAutomaticMica = -5;

        std::wstring ClearCard(const std::wstring& name, JsonObject const& o)
        {
            const auto now = o.GetNamedString(L"material", L"");
            if (now == L"custom") return {};
            if (now == L"mica")
            {
                double value = o.GetNamedBoolean(L"clearSet", true) ? o.GetNamedNumber(L"clear", 0.5) * 100 : kAutomaticMica;
                return Card(L"&#xE81E;", Str(L"transparency"), L"", NumSlider(name, std::round(value), kAutomaticMica, 100, 5, L"%", kAutomaticMica));
            }
            if (now == L"liquid") return Card(L"&#xE81E;", Str(L"frost"), L"", FrostSlider(name + L"Frost", o.GetNamedNumber(L"clear", 0.5), o.GetNamedNumber(L"clearDef", 0.5)));
            return Card(L"&#xE81E;", Str(L"transparency"), now == L"acrylic" ? Str(L"clearTaskbar") : L"", Percent(name, o.GetNamedNumber(L"clear", 0.5), o.GetNamedNumber(L"clearDef", 0.5)));
        }

        // A font: the default, then a few of Windows' own, each shown in itself.
        std::wstring FontBox(const std::wstring& name, const std::wstring& font, const wchar_t* defaultLabel = L"fontDefault")
        {
            std::wstring x = Opt(L"", Str(defaultLabel), font.empty());
            for (const wchar_t* n : { L"Segoe UI Variable Text", L"Segoe UI Variable Display", L"Bahnschrift", L"Georgia", L"Sitka Text", L"Consolas", L"Segoe Print", L"Ink Free", L"Comic Sans MS" })
                x += L"<ComboBoxItem Tag=\"" + std::wstring(n) + L"\"" + Sel(font == n) + L" AutomationProperties.Name=\"" + n + L"\"><TextBlock Text=\"" + n + L"\" FontFamily=\"" + n + L"\"/></ComboBoxItem>";
            return ComboOf(name, x);
        }

        // A note inside a group, in line with its heading.
        std::wstring WNote(const std::wstring& text)
        {
            return L"<Border Padding=\"18,0,16,8\"><TextBlock Text=\"" + text + L"\" Style=\"{StaticResource DbxNoteTextStyle}\"/></Border>";
        }

        std::wstring FlatRows(std::wstring body, bool firstLine)
        {
            const std::wstring card = L"<Border Style=\"{StaticResource DbxCardStyle}\"", row = L"<Border Style=\"{StaticResource DbxRowStyle}\"";
            for (size_t i = 0; (i = body.find(card, i)) != std::wstring::npos; i += row.size()) body.replace(i, card.size(), row);
            if (!firstLine && body.rfind(row, 0) == 0) body.insert(row.size(), L" BorderThickness=\"0\"");
            return body;
        }

        // The switch or selector is also the group's heading. No second click to reveal its settings.
        // `come`: its options come and go with what is chosen, in place, so without any it is made the same.
        std::wstring WithOptions(std::wstring header, std::wstring options, bool come = false)
        {
            if (options.empty() && !come) return header;
            auto row = FlatRows(std::move(header), false);
            row.insert(row.find(L'>'), L" MinHeight=\"66\"");
            return L"<Border Style=\"{StaticResource DbxCardStyle}\" Padding=\"0\"><StackPanel>" + row +
                   FlatRows(std::move(options), true) + L"</StackPanel></Border>";
        }

        // An expandable group: its header is as tall as a card, and the cards in `body` become
        // flat rows with a line between them.
        std::wstring Group(const std::wstring& name, const std::wstring& glyph, const std::wstring& title, bool open, std::wstring body, const std::wstring& sub = L"", const std::wstring& subName = L"", bool lazy = true)
        {
            std::wstring x = L"<Expander x:Name=\"" + name + L"\" HorizontalAlignment=\"Stretch\" HorizontalContentAlignment=\"Stretch\" Padding=\"0\" AutomationProperties.Name=\"" + title + L"\"" + (open ? L" IsExpanded=\"True\"" : L"") + L">"
                             L"<Expander.Header><Grid ColumnSpacing=\"16\" MinHeight=\"66\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                             L"<FontIcon Glyph=\"" + glyph + L"\" FontSize=\"20\" Margin=\"2,0,4,0\" VerticalAlignment=\"Center\"/><StackPanel Grid.Column=\"1\" VerticalAlignment=\"Center\"><TextBlock Text=\"" + title + L"\" TextTrimming=\"CharacterEllipsis\"/>";
            if (!subName.empty())
                x += L"<TextBlock x:Name=\"" + subName + L"\" Text=\"" + sub + L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" TextTrimming=\"CharacterEllipsis\" TextWrapping=\"NoWrap\"/>";
            // A closed group's cards are made when it opens (FillGroup).
            if (!open && lazy) return x + L"</StackPanel></Grid></Expander.Header><StackPanel x:Name=\"" + name + L"Lazy\"/></Expander>";
            return x + L"</StackPanel></Grid></Expander.Header><StackPanel>" + FlatRows(std::move(body), false) + L"</StackPanel></Expander>";
        }

        // Shared by Appearance pages. Keep the primary choices visible, then put
        // details in named expanders. Index each row in the same group it renders in.
        struct Appearance
        {
            std::wstring rows, page;
            std::wstring previous = g.indexGroup;
            const wchar_t* name = nullptr;
            const wchar_t* glyph = nullptr;
            const wchar_t* title = nullptr;

            ~Appearance() { g.indexGroup = previous; }

            void Close()
            {
                if (name)
                    page += Group(name, glyph, Str(title), g.lookGroups.contains(name), std::move(rows), L"", L"", false);
                else
                    page += rows;
                rows.clear();
                g.indexGroup = previous;
            }

            void Customize(const wchar_t* id, const wchar_t* icon, const wchar_t* key)
            {
                Close();
                if (!name) page += Section(Str(L"fineTune"));
                name = id;
                glyph = icon;
                title = key;
                g.indexGroup = id;
            }

            std::wstring Finish()
            {
                Close();
                return std::move(page);
            }
        };

        std::wstring LookLink(const std::wstring& name, const wchar_t* title, const wchar_t* desc)
        {
            if (g.indexing) return {}; // The destination and its controls have their own results.
            // (It only goes to a page: nothing locks that.)
            const std::wstring need = std::exchange(g_need, {});
            auto card = Card(L"&#xE790;", Str(title), Str(desc), Btn(name, Str(L"lookLink")));
            g_need = need;
            return card;
        }

        // Pictures side by side, `perRow` of them where the page is wide; as few as fit at `minW`
        // each where it is not (see Reflow).
        std::wstring TileGrid(std::vector<std::wstring> const& tiles, int perRow, int minW)
        {
            std::wstring x = L"<Grid Tag=\"Tiles|" + std::to_wstring(perRow) + L"|" + std::to_wstring(minW) + L"\" ColumnSpacing=\"8\" RowSpacing=\"8\"><Grid.ColumnDefinitions>";
            for (int i = 0; i < perRow; i++) x += L"<ColumnDefinition Width=\"*\"/>";
            x += L"</Grid.ColumnDefinitions><Grid.RowDefinitions>";
            for (size_t i = 0; i < (tiles.size() + perRow - 1) / perRow; i++) x += L"<RowDefinition Height=\"Auto\"/>";
            x += L"</Grid.RowDefinitions>";
            for (size_t i = 0; i < tiles.size(); i++)
                x += L"<Grid Grid.Column=\"" + std::to_wstring(i % perRow) + L"\" Grid.Row=\"" + std::to_wstring(i / perRow) + L"\">" + tiles[i] + L"</Grid>";
            return x + L"</Grid>";
        }

        // What is behind a sample that follows the settings while they are changed: a photograph
        // (settings/back_PAGE.jpg, _l in the light theme; tools/art/gallery.py), as in the feature
        // pictures. `attrs`: the grid's; `content` lies over it. The brush is the app's own
        // (App.xaml, DbxBack_PAGE), so all of a page's tiles share one picture and visiting the
        // page again does not load another.
        std::wstring PreviewBack(const std::wstring& page, const std::wstring& attrs, const std::wstring& content, const wchar_t* corner = L"8")
        {
            return L"<Grid Background=\"Transparent\" CornerRadius=\"" + std::wstring(corner) + L"\" " + attrs + L"><Border CornerRadius=\"" + corner +
                   L"\" IsHitTestVisible=\"False\" Background=\"{ThemeResource DbxBack_" + page + L"}\"/>" + content + L"</Grid>";
        }

        // The photograph behind blurred, as Mica and Acrylic do on the desktop.
        std::wstring Frost(const std::wstring& name, const std::wstring& corner)
        {
            return L"<Border" + (name.empty() ? std::wstring() : L" x:Name=\"" + name + L"\"") + L" CornerRadius=\"" + corner + L"\" IsHitTestVisible=\"False\"><Border.Background>"
                   L"<AcrylicBrush TintColor=\"Transparent\" TintOpacity=\"0\" TintLuminosityOpacity=\"0\" FallbackColor=\"Transparent\"/></Border.Background></Border>";
        }

        // White lettering as on the desktop: a dark copy of it just under it.
        std::wstring DesktopName(const std::wstring& text, double size)
        {
            // (A screen reader hears it once.)
            auto t = [&](const wchar_t* color, const wchar_t* margin, bool shade = true)
            { return L"<TextBlock" + std::wstring(shade ? L" AutomationProperties.AccessibilityView=\"Raw\"" : L"") + L" Text=\"" + text + L"\" FontSize=\"" + Num(size) + L"\" Foreground=\"" + color + L"\" Margin=\"" + margin + L"\" HorizontalAlignment=\"Center\" TextTrimming=\"CharacterEllipsis\"/>"; };
            return L"<Grid>" + t(L"#73000000", L"0,2,0,0") + t(L"#99000000", L"1,1,0,0") + t(L"White", L"0,0,1,2", false) + L"</Grid>";
        }

        // A choice shown by a picture the desktop drew of it (settings/PICTURE.jpg, tools/art).
        std::wstring Pic(const std::wstring& name, const std::wstring& size, const wchar_t* corner = L"8", const wchar_t* clip = nullptr, const std::wstring& key = L"");
        std::wstring PictureTile(const std::wstring& name, const std::wstring& title, const std::wstring& picture)
        {
            return L"<Button x:Name=\"" + name + L"\" Style=\"{StaticResource DbxPresetButtonStyle}\" AutomationProperties.Name=\"" + title +
                   L"\"><StackPanel Spacing=\"6\"><Viewbox><Grid Width=\"448\" Height=\"252\">" + Pic(picture, L"", L"10", nullptr, L"") +
                   L"</Grid></Viewbox><TextBlock Text=\"" + title + L"\" TextAlignment=\"Center\" TextWrapping=\"Wrap\"/></StackPanel></Button>";
        }

        std::wstring PresetTile(const std::wstring& name, const std::wstring& title, const std::wstring& picture,
                                const wchar_t* page, const wchar_t* layout = L" Height=\"92\"")
        {
            return L"<Button x:Name=\"" + name + L"\" Style=\"{StaticResource DbxPresetButtonStyle}\" AutomationProperties.Name=\"" + title +
                   L"\"><StackPanel Spacing=\"6\">" + PreviewBack(page, layout, picture, L"5") +
                   L"<TextBlock Text=\"" + title + L"\" TextAlignment=\"Center\" TextWrapping=\"Wrap\"/></StackPanel></Button>";
        }

        // A switch as Windows Settings shows it: "On"/"Off" on its left, the switch at the card's
        // right edge (a plain ToggleSwitch is 154 wide with its text on the right, so the switch
        // sits left of the other controls).
        std::wstring Toggle(const std::wstring& name, bool on, bool enabled = true)
        {
            return L"<StackPanel Orientation=\"Horizontal\" Spacing=\"12\" HorizontalAlignment=\"Right\">"
                   L"<TextBlock x:Name=\"" + name + L"State\" Text=\"" + Str(on ? L"toggleOn" : L"toggleOff") + L"\" VerticalAlignment=\"Center\" AutomationProperties.AccessibilityView=\"Raw\"/>"
                   L"<ToggleSwitch x:Name=\"" + name + L"\" OnContent=\"\" OffContent=\"\" MinWidth=\"0\" Width=\"40\" Margin=\"0\"" +
                   (enabled ? L"" : L" IsEnabled=\"False\"") + (on ? L" IsOn=\"True\"" : L"") + L"/></StackPanel>";
        }

        // Cards of the same setting for each box: `control` makes one box's.
        std::wstring EachBox(const wchar_t* head, std::function<std::wstring(JsonObject const&, std::wstring const& id)> const& control)
        {
            std::wstring x = Section(Str(head));
            auto boxes = g.data.GetNamedArray(L"boxes", JsonArray());
            if (boxes.Size() == 0) x += L"<TextBlock Text=\"" + Str(L"noBoxes") + L"\" Style=\"{StaticResource DbxNoteTextStyle}\" Margin=\"1,0,0,8\"/>";
            for (auto const& b : boxes)
            {
                auto o = b.GetObject();
                x += Card(L"&#xE8A9;", Esc(std::wstring(o.GetNamedString(L"title", L"").c_str())), L"", control(o, std::to_wstring((long long)o.GetNamedNumber(L"id"))));
            }
            return x;
        }

        std::wstring VersionLine()
        {
            return Caption(L"Deskboxes " + Esc(std::wstring(g.data.GetNamedObject(L"app", JsonObject()).GetNamedString(L"version", L"").c_str())), L"1,12,0,0");
        }

        std::wstring Note(const std::wstring& text)
        {
            return L"<TextBlock Text=\"" + text + L"\" Style=\"{StaticResource DbxNoteTextStyle}\" Margin=\"1,0,0,8\"/>";
        }

        std::wstring IconButton(const std::wstring& name, const wchar_t* glyph, const std::wstring& tip, bool enabled)
        {
            return L"<Button x:Name=\"" + name + L"\" Style=\"{StaticResource DbxIconButtonStyle}\" ToolTipService.ToolTip=\"" + tip + L"\" AutomationProperties.Name=\"" + tip + L"\"" +
                   (enabled ? L"" : L" IsEnabled=\"False\"") + L"><FontIcon Glyph=\"" + glyph + L"\" FontSize=\"14\"/></Button>";
        }

        // Tabs icons can be sorted into (Tag = tab id).
        std::wstring TargetBox(const std::wstring& name, double current, const std::wstring& none)
        {
            std::wstring x;
            if (!none.empty()) x += Opt(L"0", none, current == 0);
            for (auto const& t : g.data.GetNamedArray(L"targets", JsonArray()))
            {
                auto o = t.GetObject();
                double id = o.GetNamedNumber(L"id");
                x += Opt(std::to_wstring((long long)id), Esc(std::wstring(o.GetNamedString(L"name").c_str())), id == current);
            }
            return ComboOf(name, x);
        }

        // One rule: If <kind> <condition> / put into <tab>, its switch, up, down and delete.
        std::wstring RuleCard(JsonObject const& r, uint32_t idx, uint32_t n)
        {
            std::wstring p = L"R" + std::to_wstring((long long)r.GetNamedNumber(L"id"));
            std::wstring kind = r.GetNamedString(L"kind", L"type").c_str();
            std::wstring op = r.GetNamedString(L"op", L"").c_str();
            std::wstring val = Esc(std::wstring(r.GetNamedString(L"value", L"").c_str()));
            std::wstring name = Str(L"ruleIf"), then = Str(L"ruleThen");
            auto list = [&](const wchar_t* part, int width, const std::wstring& items)
            {
                // (Each named for what it is: a screen reader said "If" for all three.)
                std::wstring what = name + L", " + Str(std::wstring(part) == L"Kind" ? L"ruleAccKind" : L"ruleAccOp");
                return L"<ComboBox x:Name=\"" + p + part + L"\" AutomationProperties.Name=\"" + what + L"\" HorizontalAlignment=\"Stretch\"" + (width ? L" MinWidth=\"" + std::to_wstring(width) + L"\"" : std::wstring()) + L">" + items + L"</ComboBox>";
            };
            auto text = [&](const std::wstring& hint, const std::wstring& tip)
            {
                return L"<TextBox x:Name=\"" + p + L"Val\" AutomationProperties.Name=\"" + name + L", " + Str(L"ruleAccValue") + L"\" PlaceholderText=\"" + hint + L"\"" + (tip.empty() ? std::wstring() : L" ToolTipService.ToolTip=\"" + tip + L"\"") + L" Text=\"" + val + L"\"/>";
            };
            // (`said`: the unit for a screen reader, the same for every number.)
            auto number = [&](const std::wstring& unit, const std::wstring& said)
            {
                return L"<Grid ColumnSpacing=\"8\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\" MinWidth=\"64\" MaxWidth=\"120\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions><NumberBox x:Name=\"" + p + L"Val\" AutomationProperties.Name=\"" + name + L", " + Str(L"ruleAccValue") + L", " + said +
                       L"\" Minimum=\"0\" SmallChange=\"1\" SpinButtonPlacementMode=\"Compact\" Value=\"" + Num(_wtof(val.c_str())) + L"\"/><TextBlock x:Name=\"" + p + L"Unit\" Grid.Column=\"1\" Text=\"" + unit + L"\" VerticalAlignment=\"Center\"/></Grid>";
            };
            std::vector<std::wstring> parts{ list(L"Kind", 150, Opt(L"type", Str(L"kindType"), kind == L"type") + Opt(L"name", Str(L"kindName"), kind == L"name") +
                 Opt(L"link", Str(L"kindLink"), kind == L"link") + Opt(L"ext", Str(L"kindExt"), kind == L"ext") + Opt(L"age", Str(L"kindAge"), kind == L"age") + Opt(L"size", Str(L"kindSize"), kind == L"size")) };
            if (kind == L"name" || kind == L"link")
            {
                bool link = kind == L"link";
                parts.push_back(list(L"Op", 130, Opt(L"contains", Str(L"opContains"), op == L"contains") + Opt(L"starts", Str(L"opStarts"), op == L"starts") + Opt(L"ends", Str(L"opEnds"), op == L"ends") + Opt(L"is", Str(L"opIs"), op == L"is")));
                // (A shortcut target is hard to guess: the hover note shows what one looks like.)
                parts.push_back(text(Str(link ? L"linkHint" : L"textHint"), link ? Str(L"linkNote") : std::wstring()));
            }
            else if (kind == L"ext")
                parts.push_back(text(Str(L"extHint"), L""));
            else if (kind == L"age")
            {
                parts.push_back(list(L"Op", 130, Opt(L"newer", Str(L"opNewer"), op != L"older") + Opt(L"older", Str(L"opOlder"), op == L"older")));
                double days = _wtof(val.c_str());
                std::wstring day = op == L"older" ? L"dayOld" : L"dayNew";
                parts.push_back(number(Str((day + (days == 1 ? L"1" : days == std::floor(days) ? L"" : L"Part")).c_str()), Str(L"inDays")));
            }
            else if (kind == L"size")
            {
                parts.push_back(list(L"Op", 130, Opt(L"larger", Str(L"opLarger"), op != L"smaller") + Opt(L"smaller", Str(L"opSmaller"), op == L"smaller")));
                parts.push_back(number(Str(L"mb"), Str(L"mb")));
            }
            else
            {
                std::wstring items;
                for (auto const& c : g.data.GetNamedArray(L"categories", JsonArray()))
                {
                    auto o = c.GetObject();
                    std::wstring id = o.GetNamedString(L"id").c_str();
                    items += Opt(id, Esc(std::wstring(o.GetNamedString(L"name").c_str())), id == op);
                }
                parts.push_back(list(L"Op", 0, items));
            }
            // (As wide as the others where there is room, see the column.)
            std::wstring target = NameControls(TargetBox(p + L"Target", r.GetNamedNumber(L"target", 0), L""), then, L"");
            target.replace(target.find(L" Width=\""), target.find(L">") - target.find(L" Width=\""), L" HorizontalAlignment=\"Stretch\"");
            std::wstring cols, rows, cells;
            for (size_t i = 0; i < parts.size(); i++)
            {
                cols += i + 1 < parts.size() ? L"<ColumnDefinition Width=\"Auto\"/>" : L"<ColumnDefinition Width=\"*\"/>";
                rows += L"<RowDefinition Height=\"Auto\"/>";
                cells += L"<Grid Grid.Column=\"" + std::to_wstring(i) + L"\">" + parts[i] + L"</Grid>";
            }
            std::wstring x = L"<Border Style=\"{StaticResource DbxCardStyle}\"><Grid Tag=\"CardW\" ColumnSpacing=\"16\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                             L"<Grid.RowDefinitions><RowDefinition Height=\"*\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>"
                             L"<Grid Grid.Column=\"1\" ColumnSpacing=\"12\" RowSpacing=\"8\" VerticalAlignment=\"Center\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                             L"<Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>"
                             L"<TextBlock Text=\"" + name + L"\" Margin=\"0,6,0,0\"/><Grid Grid.Column=\"1\" Tag=\"Flow\" ColumnSpacing=\"8\"><Grid.ColumnDefinitions>" + cols + L"</Grid.ColumnDefinitions><Grid.RowDefinitions>" + rows + L"</Grid.RowDefinitions>" + cells +
                             L"</Grid><TextBlock Grid.Row=\"1\" Text=\"" + then + L"\" VerticalAlignment=\"Center\"/><Grid Grid.Row=\"1\" Grid.Column=\"1\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\" MaxWidth=\"" + std::to_wstring(kCtlW) + L"\"/></Grid.ColumnDefinitions>" + target + L"</Grid></Grid>";
            x += L"<StackPanel Grid.Column=\"2\" Orientation=\"Horizontal\" HorizontalAlignment=\"Right\" VerticalAlignment=\"Center\"><ToggleSwitch x:Name=\"" + p + L"On\" AutomationProperties.Name=\"" + Str(L"ruleOn") + L"\" ToolTipService.ToolTip=\"" + Str(L"ruleOn") +
                 L"\" OnContent=\"\" OffContent=\"\" MinWidth=\"0\" Width=\"40\" Margin=\"0,0,12,0\" VerticalAlignment=\"Center\"" + (r.GetNamedBoolean(L"enabled", true) ? L" IsOn=\"True\"" : L"") + L"/>" + IconButton(p + L"Up", L"&#xE70E;", Str(L"moveUp"), idx > 0) +
                 IconButton(p + L"Down", L"&#xE70D;", Str(L"moveDown"), idx + 1 < n) + IconButton(p + L"Del", L"&#xE74D;", Str(L"deleteRule"), true) + L"</StackPanel>";
            return x + L"</Grid></Border>";
        }

        std::wstring PageWindow()
        {
            Appearance layout;
            auto& x = layout.rows;
            x = Section(Str(L"lookStyle"));
            {
                auto w = g.data.GetNamedObject(L"window", JsonObject());
                // Colors: Windows', the menus', or a color preset (with its accent, and for
                // Catppuccin Auto its dark flavor). A preset paints the window itself: no backdrop.
                std::wstring palette = w.GetNamedString(L"palette", L"").c_str();
                std::wstring items = Opt(L"", Str(L"winPaletteWindows"), palette.empty()) + Opt(L"menus", Str(L"winPaletteMenus"), palette == L"menus");
                items += PaletteItems(palette);
                x += Card(L"&#xE790;", Str(L"colorPalette"), L"", ComboOf(L"WinPalette", items));
                // (A preset that is only dark or only light has no theme to choose.)
                const bool both = palette.empty() || palette == L"menus" || palette == L"ctp-auto" || palette.rfind(L"plain-", 0) == 0;
                {
                    Need need(!both, Str(L"needBoth"));
                    x += Card(L"&#xE790;", Str(L"winTheme"), L"",
                                  Combo(L"WinTheme", w.GetNamedString(L"theme", L"").c_str(), { { L"", Str(L"winThemeAuto") }, { L"light", Str(L"winThemeLight") }, { L"dark", Str(L"winThemeDark") } }));
                }
                auto accents = w.GetNamedArray(L"accents", JsonArray());
                // (With Windows' colors it is the accent further down.)
                const bool painted = w.GetNamedValue(L"colors", JsonValue::CreateNullValue()).ValueType() == JsonValueType::Object;
                if (painted) x += AccentCard(L"WinPaletteAccent", L"", accents, w.GetNamedString(L"paletteAccent", L"").c_str(), true);
                {
                    Need need(palette != L"ctp-auto", NeedPick(L"colorPalette", Str(L"mpal_ctp-auto")));
                    x += Card(L"&#xE793;", Str(L"menuDarkFlavor"), Str(L"menuDarkFlavorDesc"),
                            Combo(L"WinDarkFlavor", w.GetNamedString(L"darkFlavor", L"mocha").c_str(),
                                { { L"frappe", Str(L"mpal_ctp-frappe") }, { L"macchiato", Str(L"mpal_ctp-macchiato") }, { L"mocha", Str(L"mpal_ctp-mocha") } }));
                }
                // Its colors by hand: from the scheme unless set.
                {
                    layout.Customize(L"WindowColorsGrp", L"&#xE790;", L"menuCustomColors");
                    Need need(palette.empty(), NeedNot(L"colorPalette", Str(L"winPaletteWindows")));
                    auto own = w.GetNamedObject(L"own", JsonObject());
                    std::vector<Swatch> swatches{ { L"", Mark(L"&#xE790;"), Str(L"winFromScheme") } };
                    for (auto const& v : w.GetNamedArray(L"named", JsonArray()))
                    {
                        auto pair = v.GetArray();
                        std::wstring rgb = pair.GetStringAt(1).c_str();
                        swatches.push_back({ rgb, Dot(rgb), PaletteColor(pair.GetStringAt(0).c_str()) });
                    }
                    for (auto role : kWindowRoles)
                        x += Card(L"&#xE790;", Str((std::wstring(L"winC_") + role).c_str()), L"", ColorField(std::wstring(L"WinColor_") + role, own.GetNamedString(role, L"").c_str(), swatches));
                }
                x += Card(L"&#xE81E;", Str(L"winBackdrop"), L"",
                          Combo(L"WinBackdrop", w.GetNamedString(L"backdrop", L"").c_str(), { { L"", L"Mica" }, { L"micaAlt", L"Mica Alt" }, { L"acrylic", Str(L"winAcrylic") } }));
                {
                    std::vector<Swatch> v{ { L"", Mark(L"&#xE790;"), Str(L"winAccentAuto") } };
                    AddBright(v);
                    if (!painted) x += Card(L"&#xE790;", Str(L"winAccent"), L"", ColorField(L"WinAccent", w.GetNamedString(L"accent", L"").c_str(), v));
                }
                layout.Customize(L"WindowOutlineGrp", L"&#xE739;", L"outline");
                // An outline around the window (as the menus'): the scheme's outline color (its
                // accent), else this window's accent; or any color.
                double ow = w.GetNamedNumber(L"outline", 0);
                x += Card(L"&#xE739;", Str(L"winOutline"), Str(L"winOutlineDesc"),
                          NumSlider(L"WinOutline", ow, 0, 4, 1, L"px", 0));
                {
                    Need need(ow <= 0, NeedAbove(L"winOutline"));
                    std::vector<Swatch> v{ { L"", Mark(L"&#xE790;"), Str(palette.empty() ? L"outlineAccent" : L"winFromScheme") } };
                    for (auto const& n : w.GetNamedArray(L"named", JsonArray()))
                    {
                        auto pair = n.GetArray();
                        std::wstring rgb = pair.GetStringAt(1).c_str();
                        v.push_back({ rgb, Dot(rgb), PaletteColor(pair.GetStringAt(0).c_str()) });
                    }
                    if (palette.empty()) AddBright(v);
                    x += Card(L"&#xE790;", Str(L"winOutlineColor"), L"", ColorField(L"WinOutlineColor", w.GetNamedString(L"outlineColor", L"").c_str(), v));
                }
            }
            return layout.Finish();
        }

        std::wstring PageGeneral()
        {
            auto app = g.data.GetNamedObject(L"app", JsonObject());
            std::wstring lang = app.GetNamedString(L"language", L"").c_str();
            std::wstring x;
            x += Card(L"&#xF133;", Str(L"setupAgain"), Str(L"setupAgainDesc"), Btn(L"RunSetup", Str(L"setupAgainBtn")));
            x += Card(L"&#xF2B7;", Str(L"language"), L"",
                      Combo(L"Language", lang, { { L"", Str(L"langAuto") }, { L"en", L"English" }, { L"pl", L"Polski" } }));
            auto ex = g.data.GetNamedObject(L"extras", JsonObject());
            x += Card(L"&#xE71E;", Str(L"ctrlWheel"), L"", Toggle(L"ExWheel", ex.GetNamedBoolean(L"ctrlWheel", true)));
            x += Card(L"&#xE962;", Str(L"rightClick"), Str(L"rightClickDesc"),
                      Combo(L"RightClick", ex.GetNamedString(L"rightClick", L"auto").c_str(),
                            { { L"auto", Str(L"rightClickAuto") }, { L"press", Str(L"rightClickPress") }, { L"release", Str(L"rightClickRelease") } }));
            // Explorer's classic menus: with Nilesoft Shell installed, that is Shell's menu.
            {
                bool ns = app.GetNamedBoolean(L"nilesoftInstalled", false);
                x += Card(L"&#xE8FD;", Str(ns ? L"nilesoft" : L"classicMenus"), Str(ns ? L"nilesoftDesc" : L"classicMenusDesc"), Toggle(L"ExplorerMenus", app.GetNamedBoolean(L"explorerMenus", false)));
            }
            x += Card(L"&#xE823;", Str(L"autostart"), L"", Toggle(L"Autostart", app.GetNamedBoolean(L"autostart", false)));
            // (With starting with Windows, not under Advanced: it closes Deskboxes, asked first.)
            x += Card(L"&#xE7E8;", Str(L"disable"), Str(L"disableDesc"), Btn(L"Disable", Str(L"disableButton")));
            // The usage ping: off unless turned on here, in setup or in the one-time question.
            auto tel = g.data.GetNamedObject(L"telemetry", JsonObject());
            x += Section(Str(L"telemetryHead"));
            x += Note(Str(L"telemetryNote"));
            // (Betas come with it, so while they're on it's locked on: Updates turns both off.)
            bool telBeta = tel.GetNamedBoolean(L"beta", false);
            x += Card(L"&#xE9D9;", Str(L"telemetry"), Str(telBeta ? L"telemetryBetaDesc" : L"telemetryDesc"), Toggle(L"Telemetry", tel.GetNamedBoolean(L"on", false), !telBeta));
            x += Card(L"&#xE943;", Str(L"telemetrySent"), L"", Btn(L"TelemetrySent", Str(L"telemetrySentButton")));
            x += Card(L"&#xE72E;", Str(L"telemetryPolicy"), L"",
                      L"<HyperlinkButton AutomationProperties.Name=\"" + Str(L"telemetryPolicy") + L"\" Content=\"" + Str(L"telemetryPolicyOpen") + L"\" NavigateUri=\"https://github.com/deskboxes/deskboxes/blob/main/docs/PRIVACY.md\"/>");
            x += Section(Str(L"advancedHead"));
            // (Being rebuilt: the step it is at, and a bar in place of the button.)
            {
                std::wstring step = app.GetNamedString(L"iconCacheStep", L"").c_str();
                if (step.empty())
                    x += Card(L"&#xE72C;", Str(L"iconCache"), Str(L"iconCacheDesc"), Btn(L"IconCache", Str(L"iconCacheButton")));
                else
                {
                    std::wstring key = L"iconCache_" + step;
                    x += Card(L"&#xE72C;", Str(L"iconCache"), Str(key.c_str()),
                              L"<ProgressBar IsIndeterminate=\"True\" Width=\"160\" VerticalAlignment=\"Center\" AutomationProperties.Name=\"" + Str(key.c_str()) + L"\"/>");
                }
            }
            return x;
        }

        std::wstring Fill(std::wstring s, const wchar_t* k, const std::wstring& v)
        {
            auto i = s.find(k);
            if (i != std::wstring::npos) s.replace(i, wcslen(k), v);
            return s;
        }

        // "today, 14:02", "yesterday, 9:15", or the date in the user's format and the time.
        std::wstring WhenText(double unix)
        {
            ULONGLONG t = (ULONGLONG)unix * 10000000ULL + 116444736000000000ULL;
            FILETIME ft{ (DWORD)t, (DWORD)(t >> 32) }, lft{};
            SYSTEMTIME st{}, now{};
            FileTimeToLocalFileTime(&ft, &lft);
            FileTimeToSystemTime(&lft, &st);
            GetLocalTime(&now);
            wchar_t tm[64] = {}, dt[128] = {};
            GetTimeFormatEx(LOCALE_NAME_USER_DEFAULT, TIME_NOSECONDS, &st, nullptr, tm, 64);
            // Days apart, by calendar date.
            auto day = [](SYSTEMTIME s)
            {
                s.wHour = s.wMinute = s.wSecond = s.wMilliseconds = 0;
                FILETIME f{};
                SystemTimeToFileTime(&s, &f);
                return (((ULONGLONG)f.dwHighDateTime << 32) | f.dwLowDateTime) / 864000000000ULL;
            };
            ULONGLONG a = day(st), b = day(now);
            if (a == b) return Str(L"updToday") + L", " + tm;
            if (a + 1 == b) return Str(L"updYesterday") + L", " + tm;
            GetDateFormatEx(LOCALE_NAME_USER_DEFAULT, DATE_SHORTDATE, &st, nullptr, dt, 128, nullptr);
            return std::wstring(dt) + L", " + tm;
        }

        // "2026-11-19" in the user's long date format.
        std::wstring LongDate(const std::wstring& iso)
        {
            SYSTEMTIME st{};
            if (iso.size() < 10 || swscanf_s(iso.c_str(), L"%hu-%hu-%hu", &st.wYear, &st.wMonth, &st.wDay) != 3) return L"";
            wchar_t dt[128] = {};
            if (!GetDateFormatEx(LOCALE_NAME_USER_DEFAULT, DATE_LONGDATE, &st, nullptr, dt, 128, nullptr)) return iso.substr(0, 10);
            return dt;
        }

        // Release notes (Markdown as written on GitHub) as text blocks: headings, bullets and
        // paragraphs; emphasis marks and link targets are left out.
        std::wstring NotesXaml(const std::wstring& md)
        {
            auto inl = [](const std::wstring& t)
            {
                std::wstring o;
                for (size_t i = 0; i < t.size(); i++)
                {
                    wchar_t c = t[i];
                    if (c == L'*' || c == L'`') continue;
                    if (c == L'_' && i + 1 < t.size() && t[i + 1] == L'_') { i++; continue; }
                    if (c == L'[')
                    {
                        size_t close = t.find(L"](", i);
                        size_t end = close == std::wstring::npos ? close : t.find(L')', close);
                        if (end != std::wstring::npos) { o += t.substr(i + 1, close - i - 1); i = end; continue; }
                    }
                    o += c;
                }
                return Esc(o);
            };
            std::wstring x, para;
            auto flush = [&]
            {
                if (!para.empty())
                    x += L"<TextBlock Text=\"" + inl(para) + L"\" TextWrapping=\"Wrap\" IsTextSelectionEnabled=\"True\"/>";
                para.clear();
            };
            size_t at = 0;
            int lines = 0;
            while (at <= md.size() && lines < 150)
            {
                size_t e = md.find(L'\n', at);
                if (e == std::wstring::npos) e = md.size();
                std::wstring ln = md.substr(at, e - at);
                at = e + 1;
                lines++;
                while (!ln.empty() && (ln.back() == L'\r' || ln.back() == L' ')) ln.pop_back();
                size_t lead = ln.find_first_not_of(L' ');
                if (lead == std::wstring::npos) { flush(); continue; }
                std::wstring t = ln.substr(lead);
                // Not for a text page: tables (the installer hashes), HTML, pictures and rules;
                // and the hashes' own heading.
                if (t[0] == L'|' || t[0] == L'<' || t.rfind(L"![", 0) == 0 || t == L"---" || t == L"***" || t == L"___" ||
                    (t[0] == L'#' && t.find(L"Installer hash") != std::wstring::npos))
                {
                    flush();
                    continue;
                }
                if (t[0] == L'#')
                {
                    flush();
                    size_t f = t.find_first_not_of(L"# ");
                    if (f == std::wstring::npos) continue;
                    x += L"<TextBlock Text=\"" + inl(t.substr(f)) + L"\" Style=\"{StaticResource BodyStrongTextBlockStyle}\" TextWrapping=\"Wrap\" Margin=\"0,8,0,0\"/>";
                }
                else if (t.size() > 1 && (t[0] == L'-' || t[0] == L'*' || t[0] == L'+' || t[0] == 0x2022) && t[1] == L' ')
                {
                    flush();
                    x += L"<Grid ColumnSpacing=\"10\" Margin=\"" + std::to_wstring(lead >= 2 ? 22 : 4) + L",0,0,0\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                         L"<TextBlock Text=\"&#x2022;\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/><TextBlock Grid.Column=\"1\" Text=\"" + inl(t.substr(2)) + L"\" TextWrapping=\"Wrap\" IsTextSelectionEnabled=\"True\"/></Grid>";
                }
                else
                    para += (para.empty() ? L"" : L" ") + t;
            }
            flush();
            return x;
        }

        // Updates, as Windows Update shows them: what the updater is doing (with its progress and
        // "Restart now"), what changed in the newest version, and the options.
        std::wstring PageUpdates()
        {
            auto up = g.data.GetNamedObject(L"update", JsonObject());
            auto st = up.GetNamedObject(L"status", JsonObject());
            std::wstring state = st.GetNamedString(L"state", L"").c_str();
            std::wstring latest = Esc(std::wstring(st.GetNamedString(L"latest", L"").c_str()));
            std::wstring version = Esc(std::wstring(up.GetNamedString(L"version", L"").c_str()));
            bool dev = state == L"dev", busy = state == L"checking" || state == L"downloading", ready = state == L"ready";
            std::wstring title = state == L"checking" ? Str(L"updChecking")
                               : state == L"downloading" ? Fill(Str(L"updDownloading"), L"{v}", latest)
                               : ready ? Fill(Str(L"updReady"), L"{v}", latest)
                               : state == L"error" ? Str(L"updError")
                               : dev ? Str(L"updDev")
                               : state == L"uptodate" ? Str(L"updUpToDateTitle")
                               : Str(L"updNever");
            std::wstring more;
            if (ready) more = Str(L"updReadyDesc");
            else if (state == L"uptodate") more = Fill(Str(L"updUpToDate"), L"{v}", version);
            else if (dev) more = Str(L"updDevDesc");
            else if (state == L"error")
            {
                std::wstring k = st.GetNamedString(L"error", L"").c_str();
                more = Str(k == L"net" ? L"updErrNet" : k == L"none" ? L"updErrNone" : k == L"server" ? L"updErrServer" : k == L"file" ? L"updErrFile" : L"updErrOther");
            }
            double checked = st.GetNamedNumber(L"checked", 0);
            std::wstring when = checked > 0 && !dev ? Fill(Str(L"updChecked"), L"{t}", WhenText(checked)) : L"";
            // The picture on the left: a turning ring while busy, otherwise what the state is.
            std::wstring icon;
            if (busy)
                icon = L"<ProgressRing IsActive=\"True\" Width=\"36\" Height=\"36\"/>";
            else
            {
                const wchar_t* glyph = ready ? L"&#xE896;" : state == L"uptodate" ? L"&#xE930;" : state == L"error" ? L"&#xE7BA;" : L"&#xE895;";
                const wchar_t* brush = ready ? L"AccentTextFillColorPrimaryBrush" : state == L"uptodate" ? L"SystemFillColorSuccessBrush" : state == L"error" ? L"SystemFillColorCautionBrush" : L"TextFillColorSecondaryBrush";
                icon = std::wstring(L"<FontIcon Glyph=\"") + glyph + L"\" FontSize=\"36\" Foreground=\"{ThemeResource " + brush + L"}\"/>";
            }
            std::wstring x = LR"(<Border Style="{StaticResource DbxPanelStyle}">
  <Grid Tag="CardW" ColumnSpacing="16"><Grid.ColumnDefinitions><ColumnDefinition Width="Auto"/><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions><Grid.RowDefinitions><RowDefinition Height="*"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>)";
            x += L"<Grid Width=\"48\" Height=\"48\" VerticalAlignment=\"Center\">" + icon + L"</Grid>";
            x += L"<StackPanel Grid.Column=\"1\" VerticalAlignment=\"Center\" Spacing=\"2\"><TextBlock Text=\"" + title + L"\" Style=\"{StaticResource SubtitleTextBlockStyle}\" TextWrapping=\"Wrap\"/>";
            if (!more.empty()) x += L"<TextBlock Text=\"" + more + L"\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" TextWrapping=\"Wrap\"/>";
            if (!when.empty()) x += L"<TextBlock Text=\"" + when + L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/>";
            if (state == L"downloading")
            {
                double pct = std::round(st.GetNamedNumber(L"progress", 0) * 100.0);
                x += L"<Grid ColumnSpacing=\"12\" Margin=\"0,10,0,0\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                     L"<ProgressBar x:Name=\"UpdBar\" Maximum=\"100\" Value=\"" + Num(pct) + L"\" VerticalAlignment=\"Center\"" + (pct <= 0 ? L" IsIndeterminate=\"True\"" : L"") + L"/>"
                     L"<TextBlock x:Name=\"UpdPct\" Grid.Column=\"1\" Text=\"" + Num(pct) + L"%\" Style=\"{StaticResource CaptionTextBlockStyle}\" MinWidth=\"32\" TextAlignment=\"Right\"/></Grid>";
            }
            x += L"</StackPanel><StackPanel Grid.Column=\"2\" Orientation=\"Horizontal\" Spacing=\"8\" HorizontalAlignment=\"Right\" VerticalAlignment=\"Center\">";
            if (ready) x += Btn(L"UpdateInstall", Str(L"updRestart"), true, true);
            else x += Btn(L"UpdateNow", Str(L"updNow"), !dev && !busy);
            x += L"</StackPanel></Grid></Border>";

            // What's new.
            std::wstring notes = st.GetNamedString(L"notes", L"").c_str();
            std::wstring nv = Esc(std::wstring(st.GetNamedString(L"notes_version", L"").c_str()));
            std::wstring date = LongDate(st.GetNamedString(L"notes_date", L"").c_str());
            std::wstring head = Str(L"updWhatsNew");
            x += Section(nv.empty() ? Str(L"updWhatsNewHead") : Fill(head, L"{v}", nv));
            x += LR"(<Border Style="{StaticResource DbxPanelStyle}"><StackPanel Spacing="6">)";
            if (!date.empty()) x += L"<TextBlock Text=\"" + Esc(date) + L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/>";
            std::wstring body = NotesXaml(notes);
            x += body.empty() ? L"<TextBlock Text=\"" + Str(L"updNoNotes") + L"\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" TextWrapping=\"Wrap\"/>" : body;
            x += L"</StackPanel></Border>";

            // Options.
            x += Section(Str(L"updOptions"));
            x += Card(L"&#xE895;", Str(L"updAuto"), Str(L"updAutoDesc"), Toggle(L"UpdateAuto", up.GetNamedBoolean(L"auto", true)));
            x += Card(L"&#xE7C1;", Str(L"updBeta"), Str(L"updBetaDesc"), Toggle(L"UpdateBeta", up.GetNamedBoolean(L"beta", false)));
            x += Card(L"&#xE946;", Str(L"updInstalled"), L"Deskboxes " + version,
                      L"<HyperlinkButton Content=\"" + Str(L"updAllReleases") + L"\" NavigateUri=\"https://github.com/deskboxes/deskboxes/releases\"/>");
            return x;
        }

        std::wstring PageBoxes()
        {
            std::wstring x = LookLink(L"GoBoxLooks", L"pageStyles", L"boxLookLink");
            auto boxes = g.data.GetNamedArray(L"boxes", JsonArray());
            x += Section(Str(L"boxesHere"));
            if (boxes.Size() == 0) x += Note(Str(L"noBoxes"));
            // A box's own settings are in its Box settings window (the same as its menu opens).
            for (auto const& b : boxes)
            {
                if (b.ValueType() != JsonValueType::Object) continue;
                auto o = b.GetObject();
                auto tabs = o.GetNamedArray(L"tabs", JsonArray());
                for (auto const& entry : tabs)
                {
                    auto member = entry.GetObject();
                    long long tabId = (long long)member.GetNamedNumber(L"id");
                    std::wstring desc = Esc(member.GetNamedString(L"folderPath", L"").c_str());
                    auto detail = [&](std::wstring const& label) {
                        if (!desc.empty()) desc += L"  \x00B7  ";
                        desc += label;
                    };
                    if (tabs.Size() > 1) detail(Fill(Str(L"bsTabsDesc"), L"{n}", std::to_wstring(tabs.Size())));
                    if (member.GetNamedBoolean(L"customStyle", false)) detail(Str(L"customLook"));
                    x += Card(o.GetNamedBoolean(L"folder", false) ? L"&#xE8B7;" : L"&#xE8A9;", Esc(member.GetNamedString(L"title", L"").c_str()), desc,
                              Btn(L"BoxOpen" + std::to_wstring(tabId), Str(L"bsOpenBtn")));
                }
            }
            return x;
        }

        // ------------------------------------------------------------ widgets

        // The kinds, as the desktop's menu names them (and with its glyphs).
        struct WKind { const wchar_t* kind; const wchar_t* glyph; const wchar_t* name; const wchar_t* desc; };
        const WKind kWKinds[] = {
            { L"clock", L"&#xE823;", L"wClock", L"wClockDesc" },
            { L"calendar", L"&#xE787;", L"wCalendar", L"wCalendarDesc" },
            { L"weather", L"&#xE706;", L"wWeather", L"wWeatherDesc" },
            { L"photos", L"&#xEB9F;", L"wPhotos", L"wPhotosDesc" },
            { L"stocks", L"&#xE9D2;", L"wStocks", L"wStocksDesc" },
            { L"notes", L"&#xE70B;", L"wNotes", L"wNotesDesc" },
            { L"todo", L"&#xE73A;", L"wTodo", L"wTodoDesc" },
            { L"system", L"&#xE9D9;", L"wSystem", L"wSystemDesc" },
            { L"media", L"&#xE8D6;", L"wMedia", L"wMediaDesc" },
            { L"ai", L"&#xE99A;", L"wAi", L"wAiDesc" },
            { L"controls", L"&#xE9E9;", L"wControls", L"wControlsDesc" },
            { L"clipboard", L"&#xE8C8;", L"wClipboard", L"wClipboardDesc" },
            { L"screentime", L"&#xE916;", L"wScreentime", L"wScreentimeDesc" },
            { L"bluetooth", L"&#xE702;", L"wBluetooth", L"wBluetoothDesc" },
            { L"github", L"&#xE943;", L"wGithub", L"wGithubDesc" },
        };

        // The kinds privacy mode can hide (deskboxes_core::model::PRIVATE_KINDS): their switches
        // and what each sends.
        struct PKind { const wchar_t* kind; const wchar_t* control; const wchar_t* key; };
        const PKind kPrivateKinds[] = {
            { L"notes", L"PrivHideNotes", L"privacyHide.notes" },
            { L"todo", L"PrivHideTodo", L"privacyHide.todo" },
            { L"calendar", L"PrivHideCalendar", L"privacyHide.calendar" },
            { L"photos", L"PrivHidePhotos", L"privacyHide.photos" },
            { L"stocks", L"PrivHideStocks", L"privacyHide.stocks" },
            { L"ai", L"PrivHideAi", L"privacyHide.ai" },
            { L"github", L"PrivHideGithub", L"privacyHide.github" },
            { L"screentime", L"PrivHideScreentime", L"privacyHide.screentime" },
            { L"bluetooth", L"PrivHideBluetooth", L"privacyHide.bluetooth" },
            { L"clipboard", L"PrivHideClipboard", L"privacyHide.clipboard" },
            { L"media", L"PrivHideMedia", L"privacyHide.media" },
        };

        const WKind& WKindOf(const std::wstring& kind)
        {
            for (auto const& k : kWKinds)
                if (kind == k.kind) return k;
            return kWKinds[0];
        }

        // "18:00" in the user's own time format.
        std::wstring TimeText(const std::wstring& hm)
        {
            SYSTEMTIME st{};
            if (swscanf_s(hm.c_str(), L"%hu:%hu", &st.wHour, &st.wMinute) != 2 || st.wHour > 23 || st.wMinute > 59) return hm;
            st.wYear = 2000; st.wMonth = 1; st.wDay = 1;
            wchar_t b[64] = {};
            return GetTimeFormatEx(LOCALE_NAME_USER_DEFAULT, TIME_NOSECONDS, &st, nullptr, b, 64) ? b : hm;
        }

        // An event's day: its date, or for a yearly one the month and day.
        std::wstring EventDay(const std::wstring& iso, bool yearly)
        {
            SYSTEMTIME st{};
            if (iso.size() < 10 || swscanf_s(iso.c_str(), L"%hu-%hu-%hu", &st.wYear, &st.wMonth, &st.wDay) != 3) return iso;
            // (DATE_MONTHDAY fails here: the locale's own month-and-day pattern instead.)
            wchar_t pat[80] = {}, b[128] = {};
            bool md = yearly && GetLocaleInfoEx(LOCALE_NAME_USER_DEFAULT, LOCALE_SMONTHDAY, pat, 80) > 0;
            if (!GetDateFormatEx(LOCALE_NAME_USER_DEFAULT, md ? 0 : DATE_LONGDATE, &st, md ? pat : nullptr, b, 128, nullptr)) return iso;
            return b;
        }

        // Where a clock or weather widget is: what it shows now, and a search for another place
        // (a clock's own place can be reset to this PC's time zone).
        std::wstring PlaceCard(const std::wstring& p, const std::wstring& now, bool clock, bool set)
        {
            std::wstring ctl = L"<StackPanel Orientation=\"Horizontal\" Spacing=\"8\">";
            if (clock && set) ctl += IconButton(p + L"PlaceClear", L"&#xE777;", Str(L"wPlaceClearTip"), true);
            ctl += L"<AutoSuggestBox x:Name=\"" + p + L"Place\" PlaceholderText=\"" + Str(L"wPlaceHint") + L"\" QueryIcon=\"Find\" Width=\"" + std::to_wstring(kCtlW) + L"\" VerticalAlignment=\"Center\"/></StackPanel>";
            return Card(L"&#xE909;", Str(clock ? L"wZone" : L"wPlace"), now, ctl, p + L"PlaceNow");
        }

        // The widget sidebar: on, always visible or rolled up (and how it opens), its edge, its screen.
        std::wstring WSidebar(JsonObject const& s)
        {
            bool on = s.GetNamedBoolean(L"on", false), pinned = s.GetNamedBoolean(L"pinned", false);
            std::wstring x = Card(L"&#xE8A0;", Str(L"wSideOn"), Str(L"wSideOnDesc"), Toggle(L"SideOn", on));
            Need need(!on, NeedOn(L"wSideOn"));
            x += Card(L"&#xE718;", Str(L"wSidePinned"), Str(L"wSidePinnedDesc"), Toggle(L"SidePinned", pinned));
            {
                Need opens(pinned, NeedOff(L"wSidePinned"));
                x += Card(L"&#xE8A7;", Str(L"wSideOpen"), Str(L"wSideOpenDesc"),
                              Combo(L"SideOpen", s.GetNamedBoolean(L"click", false) ? L"click" : L"point", { { L"point", Str(L"wSidePoint") }, { L"click", Str(L"wSideClick") } }));
            }
            x += Card(L"&#xE8AB;", Str(L"wSideEdge"), L"",
                      Combo(L"SideEdge", s.GetNamedBoolean(L"left", false) ? L"left" : L"right", { { L"left", Str(L"wSideLeft") }, { L"right", Str(L"wSideRight") } }));
            auto screens = s.GetNamedArray(L"screens", JsonArray());
            if (screens.Size() > 1)
            {
                std::wstring cur = std::to_wstring((long long)s.GetNamedNumber(L"screen", 0));
                std::wstring c;
                for (auto const& v : screens)
                {
                    auto o = v.GetObject();
                    std::wstring id = std::to_wstring((long long)o.GetNamedNumber(L"id", 0));
                    c += Opt(id.c_str(), Esc(std::wstring(o.GetNamedString(L"name", L"").c_str())), id == cur);
                }
                x += Card(L"&#xE7F4;", Str(L"wSideScreen"), L"", ComboOf(L"SideScreen", c));
            }
            return x;
        }

        std::wstring SidebarAppearance()
        {
            auto s = g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedObject(L"sidebar", JsonObject());
            Appearance layout;
            auto& x = layout.rows;
            // How it looks: shared widget glass, its own, or a color scheme (this window's, the
            // menus' or a preset, with its widgets in its colors); its shape.
            auto lk = s.GetNamedObject(L"look", JsonObject());
            auto def = g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedObject(L"default", JsonObject());
            std::wstring bg = lk.GetNamedString(L"bg", L"").c_str();
            bool own = bg == L"glass", scheme = bg == L"scheme";
            x = Section(Str(L"pageLook"));
            x += Card(L"&#xE771;", Str(L"wSideBg"), L"",
                      Combo(L"SideBg", own || scheme ? bg : L"", { { L"", Str(L"wSideLikeBoxes") }, { L"glass", Str(L"wSideOwn") }, { L"scheme", Str(L"wSideScheme") } }));
            {
                Need palette(!scheme, NeedPick(L"wSideBg", Str(L"wSideScheme")));
                std::wstring id = lk.GetNamedString(L"scheme", L"window").c_str();
                std::wstring items = Opt(L"window", Str(L"wSideSchemeWindow"), id == L"window") + Opt(L"menus", Str(L"winPaletteMenus"), id == L"menus");
                items += PaletteItems(id);
                x += Card(L"&#xE790;", Str(L"colorPalette"), L"", ComboOf(L"SideScheme", items));
                if (scheme && !lk.GetNamedBoolean(L"schemeOk", true)) x += Note(Str(id == L"menus" ? L"wSideSchemeNoMenus" : L"wSideSchemeNone"));
                auto accents = lk.GetNamedArray(L"accents", JsonArray());
                x += AccentCard(L"SideSchemeAccent", L"", accents, lk.GetNamedString(L"schemeAccent", L"").c_str(), true);
                if (!scheme || lk.GetNamedBoolean(L"schemeOk", true))
                    x += Card(L"&#xECA5;", Str(L"wSideSchemeWidgets"), Str(L"wSideSchemeWidgetsDesc"), Toggle(L"SideSchemeWidgets", lk.GetNamedBoolean(L"schemeWidgets", true)));
            }
            {
                Need need(!own, NeedPick(L"wSideBg", Str(L"wSideOwn")));
                x += Card(L"&#xE790;", Str(L"color"), L"", ColorBox(L"SideColor", lk.GetNamedString(L"color", L"").c_str()));
            }
            {
                Need need(!own && !scheme, NeedNot(L"wSideBg", Str(L"wSideLikeBoxes")));
                double op = scheme ? 0.9 : def.GetNamedNumber(L"opacity", 0.6);
                x += Card(L"&#xE81E;", Str(L"transparency"), L"", Percent(L"SideOpacity", 1.0 - lk.GetNamedNumber(L"opacity", op), 1.0 - op));
                Need clear(lk.GetNamedNumber(L"opacity", op) >= 1, NeedAbove(L"transparency"));
                x += Card(L"&#xE8B9;", Str(L"blur"), L"", NumSlider(L"SideBlur", lk.GetNamedNumber(L"blur", 60), 0, 80, 5, L"px", def.GetNamedNumber(L"blur", 60)));
            }
            layout.Customize(L"SideShapeGrp", L"&#xE71A;", L"menuSecShape");
            x += Card(L"&#xE71A;", Str(L"wSideRadius"), L"", NumSlider(L"SideRadius", lk.GetNamedNumber(L"radius", 12), 0, 24, 1, L"px", lk.GetNamedNumber(L"radiusDef", 12)));
            x += Card(L"&#xE81E;", Str(L"wSideShadow"), L"", Toggle(L"SideShadow", lk.GetNamedBoolean(L"shadow", true)));
            // Its outline: faint as the widgets', none, the scheme's (else the accent), or any color.
            {
                std::wstring ol = lk.GetNamedString(L"outline", L"").c_str();
                x += Card(L"&#xE739;", Str(L"outline"), L"",
                          Combo(L"SideOutline", ol, { { L"", Str(L"outlineFaint") }, { L"none", Str(L"outlineNone") }, { L"accent", Str(scheme ? L"winFromScheme" : L"outlineAccent") },
                                                      { L"white", Str(L"outlineWhite") }, { L"black", Str(L"outlineBlack") }, { L"custom", Str(L"selCustom") } }));
                {
                    Need need(ol != L"custom", NeedPick(L"outline", Str(L"selCustom")));
                    std::vector<Swatch> v;
                    for (auto const& a : lk.GetNamedArray(L"accents", JsonArray()))
                    {
                        auto pair = a.GetArray();
                        std::wstring rgb = pair.GetStringAt(1).c_str();
                        v.push_back({ rgb, Dot(rgb), PaletteColor(pair.GetStringAt(0).c_str()) });
                    }
                    if (v.empty()) AddBright(v);
                    x += Card(L"&#xE790;", Str(L"wSideOutlineColor"), L"", ColorField(L"SideOutlineColor", lk.GetNamedString(L"outlineColor", lk.GetNamedString(L"outlineRgb", L"")).c_str(), v));
                }
                {
                    Need need(ol == L"none", NeedNot(L"outline", Str(L"outlineNone")));
                    x += Card(L"&#xE7A8;", Str(L"outlineWidth"), L"", NumSlider(L"SideOutlineW", lk.GetNamedNumber(L"outlineW", 1), 0.5, 4, 0.5, L"px", lk.GetNamedNumber(L"outlineWDef", 1)));
                }
            }
            layout.Customize(L"SideSizeGrp", L"&#xE740;", L"lookSize");
            x += Card(L"&#xE7A8;", Str(L"wSideMargin"), L"", NumSlider(L"SideMargin", lk.GetNamedNumber(L"margin", 8), 0, 24, 1, L"px", lk.GetNamedNumber(L"marginDef", 8)));
            x += Card(L"&#xE740;", Str(L"wSideGap"), L"", NumSlider(L"SideGap", lk.GetNamedNumber(L"gap", 16), 4, 32, 1, L"px", lk.GetNamedNumber(L"gapDef", 16)));
            return layout.Finish();
        }

        JsonObject FaceWidgetData()
        {
            for (auto const& v : g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedArray(L"list", JsonArray()))
                if ((long long)v.GetObject().GetNamedNumber(L"id") == g.faceWidget) return v.GetObject();
            return nullptr;
        }

        // Distinguish two clocks (or notes, etc.) the same way in the list, editor
        // and search results. The actual command always carries the persistent ID.
        std::wstring WidgetName(JsonObject const& o)
        {
            auto kind = o.GetNamedString(L"kind", L"");
            std::wstring name = Str(WKindOf(kind.c_str()).name);
            int count = 0, number = 0;
            for (auto const& v : g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedArray(L"list", JsonArray()))
            {
                auto other = v.GetObject();
                if (other.GetNamedString(L"kind", L"") != kind) continue;
                ++count;
                if (other.GetNamedNumber(L"id") == o.GetNamedNumber(L"id")) number = count;
            }
            return count > 1 ? name + L" " + std::to_wstring(number) : name;
        }

        // Whether privacy mode hides what widgets of this kind show: the list then says nothing of it either.
        bool HiddenNow(const std::wstring& kind)
        {
            auto app = g.data.GetNamedObject(L"app", JsonObject());
            if (!app.GetNamedBoolean(L"privacy", false)) return false;
            if (kind == L"weather") return app.GetNamedBoolean(L"privacyPlace", true);
            for (auto const& v : app.GetNamedArray(L"privacyWidgets", JsonArray()))
                if (v.ValueType() == JsonValueType::String && v.GetString() == kind) return true;
            return false;
        }

        // The list and the desktop menu both open this editor. Index its rows against
        // the widget ID so matching a setting opens the same instance.
        std::wstring WidgetCards(JsonObject const& o, bool editor)
        {
            long long id = (long long)o.GetNamedNumber(L"id");
            std::wstring p = L"W" + std::to_wstring(id);
            struct GroupGuard
            {
                std::wstring prev;
                ~GroupGuard() { g.indexGroup = std::move(prev); g.indexWidget.clear(); }
            } groupGuard{ std::exchange(g.indexGroup, p) };
            std::wstring kind = o.GetNamedString(L"kind", L"").c_str();
            auto const& k = WKindOf(kind);
            auto name = WidgetName(o);
            if (g.indexing) g.indexWidget = Unesc(name);
            auto opts = o.GetNamedObject(L"opts", JsonObject());
            auto opt = [&](const wchar_t* key) { return std::wstring(opts.GetNamedString(key, L"").c_str()); };
            auto flag = [&](const wchar_t* key, bool def) { return o.GetNamedBoolean(key, def); };
            std::wstring size = o.GetNamedString(L"size", L"m").c_str();
            bool background = o.GetNamedBoolean(L"background", true);
            bool analog = kind == L"clock" && o.GetNamedString(L"face", L"") == L"analog";
            bool locked = o.GetNamedBoolean(L"locked", false);
            std::wstring place = Esc(opt(L"place"));
            std::wstring folder = o.GetNamedString(L"folder", L"").c_str();
            std::wstring symbols = o.GetNamedString(L"symbols", L"").c_str();

            if (!editor)
            {
                // What it is, under its name: "Medium · Analog · Tokyo".
                std::wstring sum = Str(size == L"s" ? L"wSizeS" : size == L"l" ? L"wSizeL" : L"wSizeM");
                auto also = [&](const std::wstring& s) { if (!s.empty()) sum += L"  \x00B7  " + s; };
                const bool hidden = HiddenNow(kind);
                if (!hidden && (kind == L"notes" || kind == L"todo")) also(Esc(opt(L"title")));
                if (kind == L"clock") { also(Str(analog ? L"wAnalog" : L"wDigital")); also(place.empty() ? Str(L"wLocal") : place); }
                else if (hidden) {}
                else if (kind == L"weather") also(place.empty() ? Str(L"wNoPlace") : place);
                else if (kind == L"photos") also(Esc(folder.substr(folder.find_last_of(L'\\') == std::wstring::npos ? 0 : folder.find_last_of(L'\\') + 1)));
                else if (kind == L"stocks") also(Esc(symbols));
                else if (kind == L"notes")
                {
                    std::wstring t = o.GetNamedString(L"notePlain", L"").c_str();
                    t = t.substr(0, t.find(L'\n'));
                    if (t.size() > 48) t = t.substr(0, 47) + L"\x2026";
                    also(Esc(t));
                }
                else if (kind == L"todo") also(Fill(Str(L"wLeft"), L"{n}", std::to_wstring((long long)o.GetNamedNumber(L"left", 0))));
                if (flag(L"customBackground", false)) also(Str(L"customBackground"));
                else if (!background && kind != L"photos") also(Str(L"noBackground"));
                if (o.GetNamedBoolean(L"inSidebar", false)) also(Str(L"wInSideShort"));
                else if (locked) also(Str(L"wLocked"));

                auto row = Card(k.glyph, name, sum, Btn(p + L"Edit", Str(L"faceWidget")), p + L"Sum");
                if (!g.indexing) return row;
            }
            const bool photos = kind == L"photos";
            const bool sticky = kind == L"notes" && opt(L"notestyle") == L"sticky";
            const bool media = kind == L"media";
            const bool playback = media && opt(L"controls") != L"none";
            const bool progress = media && flag(L"progress", true);
            const bool month = kind == L"calendar" && size == L"l";
            const bool onGlass = opt(L"theme") == L"glass" || (opt(L"theme").empty() && g.data.GetNamedObject(L"deskStyle", JsonObject()).GetNamedBoolean(L"widgets", false));
            // Whether some weather is a realistic sky, and whether some is not.
            const bool each = opt(L"look") == L"each";
            const bool skies = opt(L"look") == L"real" || (each && std::ranges::any_of(kWeathers, [&](auto k) { return opt(k) == L"real"; }));
            const bool plain = opt(L"look").empty() || (each && std::ranges::any_of(kWeathers, [&](auto k) { return opt(k).empty(); }));
            // (What does nothing in the style chosen is not there. Settings' search knows all of it.)
            const bool plainOnly = !onGlass || g.indexing, glassOnly = onGlass || g.indexing;
            const bool disk = kind == L"system" && size != L"s";
            // (A System monitor's readings, as it shows them, and the PC's graphics cards.)
            const auto sys = kind == L"system" ? o.GetNamedObject(L"sys", JsonObject()) : JsonObject();
            const auto cards = sys.GetNamedArray(L"cards", JsonArray());
            auto reads = [&](const wchar_t* k) { return sys.GetNamedBoolean(k, false); };
            auto panelStyle = o.GetNamedObject(L"style", JsonObject());
            const double opacity = panelStyle.GetNamedNumber(L"opacity", 0.6);
            const bool accentGlass = background && opacity > 0 && g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedBoolean(L"accentGlass", false);
            // Media falls back to glass when the cover's strength is zero.
            const double strength = o.GetNamedNumber(L"artstrength", 80);
            // (Its clear look on Glass has no cover behind it until one is chosen.)
            const auto toneAll = g.data.GetNamedObject(L"deskStyle", JsonObject()).GetNamedString(L"tone", L"");
            const bool clearGlass = onGlass && (opt(L"tone") == L"clear" || (opt(L"tone").empty() && toneAll.empty()));
            const std::wstring mode = !opt(L"artbackdrop").empty() ? std::wstring(opt(L"artbackdrop")) : clearGlass ? L"glass" : L"cover";
            const bool mediaAccent = progress || playback || (media && accentGlass && (mode == L"glass" || strength == 0));
            auto corners = [&]() {
                Need round(analog, NeedPick(L"wFace", Str(L"wDigital")));
                auto r = opt(L"radius");
                double def = photos && opt(L"frame") == L"print" ? 3.0 :
                    g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedNumber(L"radius", 8);
                return Card(L"&#xE71A;", Str(L"corners"), L"", NumSlider(p + L"Radius", r.empty() ? def : _wtof(r.c_str()), 0, 40, 1, L"px", def));
            };
            std::wstring x;
            {
                if (kind == L"clock")
                {
                    x += PlaceCard(p, place.empty() ? L"" : place, true, !place.empty());
                    {
                        Need need(analog, NeedPick(L"wFace", Str(L"wDigital")));
                        x += Card(L"&#xE823;", Str(L"wH24"), L"", Combo(p + L"H24", opt(L"h24"), { { L"", Str(L"wH24Auto") }, { L"0", Str(L"wH12") }, { L"1", Str(L"wH24On") } }));
                    }
                    x += Card(L"&#xE916;", Str(analog ? L"wSecondsHand" : L"wSeconds"), L"", Toggle(p + L"Seconds", flag(L"seconds", analog)));
                    if (plainOnly || !analog) x += Card(L"&#xE787;", Str(L"wDate"), L"", Toggle(p + L"Date", flag(L"date", true)));
                }
                else if (kind == L"calendar")
                {
                    Need need(!month, NeedPick(L"wSize", Str(L"wSizeL")));
                    x += Card(L"&#xE8FD;", Str(L"wWeeks"), L"", Toggle(p + L"Weeks", flag(L"weeks", false)));
                }
                else if (kind == L"weather")
                {
                    x += PlaceCard(p, place.empty() ? Str(L"wNoPlace") : place, false, !place.empty());
                    std::wstring u = o.GetNamedString(L"units", L"c").c_str();
                    x += Card(L"&#xE9CA;", Str(L"wUnits"), L"", Combo(p + L"Units", opt(L"units"), { { L"", Fill(Str(L"wUnitsAuto"), L"{u}", u == L"f" ? L"&#x00B0;F" : L"&#x00B0;C") }, { L"c", Str(L"wUnitsC") }, { L"f", Str(L"wUnitsF") } }));
                    // (The large one always has the days, under the hours or the details.)
                    Need need(size == L"s", NeedPick(L"wSize", Either(Str(L"wSizeM"), Str(L"wSizeL"))));
                    const std::wstring detail = o.GetNamedString(L"detail", L"hours").c_str();
                    if (size != L"l" || plain || onGlass)
                        x += Card(L"&#xE8FD;", Str(L"wDetail"), L"", Combo(p + L"Detail", detail, { { L"daily", Str(L"wDetailDays") }, { L"hours", Str(L"wDetailHours") }, { L"details", Str(L"wDetailMore") } }));
                    else
                        x += Card(L"&#xE8FD;", Str(L"wDetail"), L"", Combo(p + L"Detail", detail == L"details" ? L"details" : L"hours", { { L"hours", Str(L"wDetailHours") }, { L"details", Str(L"wDetailMore") } }));
                }
                else if (kind == L"photos")
                {
                    x += Card(L"&#xE8B7;", Str(L"wFolder"), Esc(folder), Btn(p + L"Pick", Str(L"wFolderPick")), p + L"FolderNow");
                    int every = _wtoi(opt(L"every").c_str());
                    std::wstring ev = std::to_wstring(every <= 0 ? 60 : every);
                    x += Card(L"&#xE916;", Str(L"wEvery"), L"", Combo(p + L"Every", ev, { { L"10", Str(L"wEvery10") }, { L"30", Str(L"wEvery30") }, { L"60", Str(L"wEvery60") }, { L"300", Str(L"wEvery300") }, { L"900", Str(L"wEvery900") }, { L"3600", Str(L"wEvery3600") } }));
                    x += Card(L"&#xE8B1;", Str(L"wShuffle"), L"", Toggle(p + L"Shuffle", flag(L"shuffle", true)));
                    x += Card(L"&#xE8B7;", Str(L"wSub"), L"", Toggle(p + L"Sub", flag(L"sub", true)));
                }
                else if (kind == L"stocks")
                {
                    // (Only Yahoo has the indexes; the others' free plans have the funds that follow them.)
                    bool yahoo = g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedObject(L"sources", JsonObject()).GetNamedString(L"stocks", L"") == L"yahoo";
                    x += Card(L"&#xE9D2;", Str(L"wSymbols"), Str(yahoo ? L"wSymbolsDesc" : L"wSymbolsDescFunds"), TextField(p + L"Symbols", Esc(symbols), yahoo ? L"AAPL, MSFT, ^GSPC" : L"AAPL, MSFT, SPY"));
                }
                else if (kind == L"notes")
                {
                    x += Note(Str(L"wNoteHint"));
                    x += Card(L"&#xE8AC;", Str(L"wNoteTitle"), Str(L"wNoteTitleDesc"), TextField(p + L"NoteTitle", Esc(opt(L"title")), Str(L"wNoteTitleHint")));
                    x += Card(L"&#xE823;", Str(L"wStamp"), L"", Toggle(p + L"Stamp", flag(L"stamp", false)));
                }
                else if (kind == L"todo")
                {
                    x += Note(Str(L"wTodoHint"));
                    x += Card(L"&#xE8AC;", Str(L"wTodoTitle"), L"", TextField(p + L"TodoTitle", Esc(opt(L"title")), Str(L"wTodoTitleHint")));
                    x += Card(L"&#xE8EF;", Str(L"wCount"), L"", Toggle(p + L"Count", flag(L"count", true)));
                    x += Card(L"&#xE73A;", Str(L"wHideDone"), L"", Toggle(p + L"HideDone", flag(L"hidedone", false)));
                    x += Card(L"&#xE894;", Str(L"wClearDone"), L"", Btn(p + L"ClearDone", Str(L"wClearDoneButton"), flag(L"hasDone", false)));
                }
                else if (kind == L"system")
                {
                    // (The last one stays on. Without a graphics card in this PC there is nothing about one.)
                    const int shown = reads(L"cpu") + reads(L"gpu") + reads(L"mem") + reads(L"disk") + reads(L"net");
                    auto reading = [&](const wchar_t* glyph, const wchar_t* title, const std::wstring& desc, const wchar_t* name, const wchar_t* key)
                    {
                        Need last(shown == 1 && reads(key), Str(L"wLastReading"));
                        return Card(glyph, Str(title), desc, Toggle(p + name, reads(key)));
                    };
                    x += reading(L"&#xE950;", L"wShowCpu", L"", L"Cpu", L"cpu");
                    if (cards.Size())
                    {
                        auto head = reading(L"&#xE7F4;", L"wShowGpu", L"", L"Gpu", L"gpu");
                        std::wstring which;
                        if (cards.Size() > 1)
                        {
                            Need need(!reads(L"gpu"), NeedOn(L"wShowGpu"));
                            bool found = false;
                            std::wstring items;
                            for (auto const& v : cards)
                            {
                                std::wstring card = v.GetObject().GetNamedString(L"id", L"").c_str();
                                found = found || card == opt(L"gpucard");
                                items += Opt(Esc(card), Esc(v.GetObject().GetNamedString(L"name", L"").c_str()), card == opt(L"gpucard"));
                            }
                            which = Card(L"&#xE7F4;", Str(L"wGpuCard"), L"", ComboOf(p + L"GpuCard", Opt(L"", Str(L"wGpuBusiest"), !found) + items));
                        }
                        x += WithOptions(std::move(head), std::move(which));
                    }
                    x += reading(L"&#xE964;", L"wShowMem", L"", L"Mem", L"mem");
                    {
                        // (Alone it has the room in a small one, too.)
                        Need need(!disk && shown > 1, NeedPick(L"wSize", Either(Str(L"wSizeM"), Str(L"wSizeL"))));
                        x += reading(L"&#xEDA2;", L"wShowDisk", Str(L"wShowDiskDesc"), L"Disk", L"disk");
                    }
                    x += reading(L"&#xE968;", L"wShowNet", L"", L"Net", L"net");
                }
                else if (kind == L"media")
                {
                    x += Note(Str(L"wMediaHint"));
                    const bool cover = flag(L"art", true);
                    auto art = Card(L"&#xEB9F;", Str(L"wShowArt"), L"", Toggle(p + L"Art", cover));
                    std::wstring artwork;
                    {
                        Need need(!cover, NeedOn(L"wShowArt"));
                        artwork += Card(L"&#xE9A6;", Str(L"wMediaArtFit"), L"", Combo(p + L"ArtFit", opt(L"artfit"),
                                        { { L"", Str(L"wFitFill") }, { L"fit", Str(L"wFitFit") } }));
                        artwork += Card(L"&#xE71A;", Str(L"wArtRadius"), L"",
                                        NumSlider(p + L"ArtRadius", o.GetNamedNumber(L"artradius", 6), 0, 40, 1, L"px", o.GetNamedNumber(L"artradiusDef", 6)));
                    }
                    x += WithOptions(std::move(art), std::move(artwork));
                    auto bar = Card(L"&#xE916;", Str(L"wShowProgress"), Str(L"wShowProgressDesc"), Toggle(p + L"Progress", progress));
                    {
                        Need need(!progress, NeedOn(L"wShowProgress"));
                        x += WithOptions(std::move(bar), Card(L"&#xE823;", Str(L"wMediaTimes"), L"", Toggle(p + L"Timestamps", flag(L"timestamps", size != L"s"))));
                    }
                    x += Card(L"&#xE71D;", Str(L"wShowApp"), L"", Toggle(p + L"AppName", flag(L"appname", true)));
                    x += Card(L"&#xE8D4;", Str(L"wMediaArtist"), L"", Toggle(p + L"Artist", flag(L"artist", true)));
                    // (Only the large one has room for them.)
                    {
                        Need room(size != L"l", NeedPick(L"wSize", Str(L"wSizeL")));
                        const bool lyrics = flag(L"lyrics", false);
                        auto head = Card(L"&#xE8D6;", Str(L"wLyrics"), Str(L"wLyricsDesc"), Toggle(p + L"Lyrics", lyrics));
                        Need need(!lyrics, NeedOn(L"wLyrics"));
                        x += WithOptions(std::move(head), Card(L"&#xE8D2;", Str(L"wLyricsWords"), Str(L"wLyricsWordsDesc"), Toggle(p + L"LyricsWords", flag(L"lyricswords", true))));
                    }
                    auto controls = Card(L"&#xE768;", Str(L"wMediaControls"), L"", Combo(p + L"Controls", opt(L"controls"),
                               { { L"", Str(L"wMediaControlsFull") }, { L"play", Str(L"wMediaControlsPlay") }, { L"none", Str(L"wMediaControlsNone") } }));
                    std::wstring buttons;
                    {
                        Need need(!playback, NeedNot(L"wMediaControls", Str(L"wMediaControlsNone")));
                        buttons += Card(L"&#xE768;", Str(L"wMediaButtonStyle"), L"", Combo(p + L"ButtonStyle", opt(L"buttonstyle") == L"bare" ? L"" : opt(L"buttonstyle"),
                                        { { L"", Str(L"colorAuto") }, { L"pill", Str(L"wMediaPill") }, { L"tiles", Str(L"wMediaTiles") } }));
                        buttons += Card(L"&#xE740;", Str(L"wMediaButtonSize"), L"", NumSlider(p + L"ButtonScale",
                                        o.GetNamedNumber(L"buttonscale", 100), 80, 120, 5, L"%", o.GetNamedNumber(L"buttonscaleDef", 100)));
                    }
                    x += WithOptions(std::move(controls), std::move(buttons));
                }

                else if (kind == L"ai")
                {
                    // (On by themselves where signed in on this PC.)
                    const bool claude = flag(L"aiClaudeFound", false), codex = flag(L"aiCodexFound", false), antigravity = flag(L"aiAntigravityFound", false);
                    {
                        Need need(!claude, Str(L"wClaudeSignIn"));
                        x += Card(Logo(Ai::Claude), Str(L"wClaudeAllow"), claude ? Str(L"wClaudeConsent") : L"", Toggle(p + L"AiClaude", claude && flag(L"aiClaude", true)));
                    }
                    {
                        Need need(!codex, Str(L"wCodexSignIn"));
                        x += Card(Logo(Ai::Codex), Str(L"wCodexAllow"), codex ? Str(L"wCodexConsent") : L"", Toggle(p + L"AiCodex", codex && flag(L"aiCodex", true)));
                    }
                    Need need(!antigravity, Str(L"wAntigravityMissing"));
                    x += Card(Logo(Ai::Antigravity), Str(L"wAntigravityAllow"), antigravity ? Str(L"wAntigravityConsent") : L"", Toggle(p + L"AiAntigravity", antigravity && flag(L"aiAntigravity", true)));
                }
                else if (kind == L"controls")
                {
                    x += Note(Str(L"wOutputDesc"));
                    x += Note(Str(L"wBrightnessDesc"));
                }
                else if (kind == L"clipboard")
                {
                    auto wd = g.data.GetNamedObject(L"widgets", JsonObject());
                    x += Card(L"&#xE765;", Str(L"wQuick"), Str(L"wQuickDesc"), Combo(p + L"Quick", std::wstring(wd.GetNamedString(L"quickPaste", L"")),
                              { { L"", Str(L"aboveNone") }, { L"alt+v", L"Alt + V" }, { L"ctrl+alt+v", L"Ctrl + Alt + V" }, { L"ctrl+shift+v", L"Ctrl + Shift + V" } }));
                    if (!wd.GetNamedBoolean(L"quickPasteOk", true))
                        x += L"<InfoBar IsOpen=\"True\" IsClosable=\"False\" Severity=\"Warning\" Message=\"" + Str(L"wQuickTaken") + L"\"/>";
                    x += Card(L"&#xE81C;", Str(L"wClipKeep"), Str(L"wClipKeepDesc"), Combo(p + L"ClipKeep", std::wstring(wd.GetNamedString(L"clipKeep", L"")),
                              { { L"0", Str(L"wClipKeep0") }, { L"1", Str(L"wClipKeep1") }, { L"7", Str(L"wClipKeep7") }, { L"", Str(L"wClipKeep30") }, { L"all", Str(L"wClipKeepAll") } }));
                    x += Card(L"&#xE74D;", Str(L"wClearClipboard"), Str(L"wClearClipboardDesc"), Btn(p + L"ClearClipboard", Str(L"wClearClipboard")));
                }
                else if (kind == L"screentime")
                {
                    x += Note(Str(L"wScreenSettingsDesc"));
                }
                else if (kind == L"bluetooth")
                {
                    {
                        Need need(size == L"s", NeedPick(L"wSize", Either(Str(L"wSizeM"), Str(L"wSizeL"))));
                        x += Card(L"&#xE8FD;", Str(L"wBtView"), L"", Combo(p + L"BtView", opt(L"view"), { { L"", Str(L"wBtList") }, { L"tiles", Str(L"wBtTiles") } }));
                    }
                    Need need(size != L"s", NeedPick(L"wSize", Str(L"wSizeS")));
                    std::wstring items = Opt(L"", Str(L"wBtFirst"), opt(L"device").empty());
                    bool there = opt(L"device").empty();
                    for (auto const& v : o.GetNamedArray(L"btDevices", JsonArray()))
                    {
                        std::wstring dev = v.GetObject().GetNamedString(L"id", L"").c_str();
                        there = there || dev == opt(L"device");
                        items += Opt(Esc(dev), Esc(v.GetObject().GetNamedString(L"name", L"").c_str()), dev == opt(L"device"));
                    }
                    if (!there) items += Opt(Esc(opt(L"device")), Str(L"wBtGoneOne"), true);
                    x += Card(L"&#xE702;", Str(L"wBtDevice"), L"", ComboOf(p + L"BtDevice", items));
                }
                else if (kind == L"github")
                {
                    const bool saved = o.GetNamedBoolean(L"githubTokenSet", false);
                    std::wstring entry = L"<StackPanel Spacing=\"6\" HorizontalAlignment=\"Right\"><PasswordBox x:Name=\"" + p +
                        L"GithubPassword\" PasswordRevealMode=\"Hidden\" MaxLength=\"512\" Width=\"" + std::to_wstring(kCtlW) +
                        L"\" AutomationProperties.Name=\"" + Str(L"wGithubToken") + L"\" AutomationProperties.HelpText=\"" + Str(L"wGithubTokenDesc") + L"\"/>";
                    entry += Btn(p + L"GithubSave", Str(L"wGithubTokenSave"), false) + L"</StackPanel>";
                    x += Card(L"&#xE192;", Str(L"wGithubToken"), Str(L"wGithubTokenDesc"), entry);
                    if (saved)
                        x += Card(L"&#xE73E;", Str(L"wGithubTokenSet"), L"", Btn(p + L"GithubRemove", Str(L"wGithubTokenRemove")));
                    if (o.GetNamedBoolean(L"githubTokenFailed", false))
                        x += Note(Str(L"wGithubTokenFailed"));
                }

            }

            x += Section(Str(L"pageLook"));
            auto toneCard = [&]() {
                return Card(L"&#xE790;", Str(L"widgetTone"), L"", Combo(p + L"Tone", opt(L"tone"), { { L"", Str(L"widgetToneAll") }, { L"clear", Str(L"widgetToneClear") }, { L"dark", Str(L"winThemeDark") }, { L"light", Str(L"winThemeLight") }, { L"auto", Str(L"widgetToneAuto") } }));
            };
            // How it looks: its size, its own options, and (a photo frame's frame is its
            // background) a background as a box has, its color, transparency and blur under it.
            x += Card(L"&#xE740;", Str(L"wSize"), L"", Combo(p + L"Size", size, { { L"s", Str(L"wSizeS") }, { L"m", Str(L"wSizeM") }, { L"l", Str(L"wSizeL") } }));
            // Then its style, on which all else depends.
            // (The weather's is with its own looks.)
            if (kind != L"weather")
            {
                // (Without a background there is no glass.)
                Need need(!background, NeedOn(L"wBg"));
                x += Card(L"&#xE771;", Str(L"lookStyle"), L"", Combo(p + L"Theme", opt(L"theme"), { { L"", Str(L"wStyleAll") }, { L"windows", Str(L"style_windows") }, { L"glass", Str(L"style_glass") } }));
                if (glassOnly) x += toneCard();
            }
            if (kind == L"clock")
            {
                x += Card(L"&#xE823;", Str(L"wFace"), L"", Combo(p + L"Face", analog ? L"analog" : L"", { { L"", Str(L"wDigital") }, { L"analog", Str(L"wAnalog") } }));
                {
                    Need need(!analog, NeedPick(L"wFace", Str(L"wAnalog")));
                    if (plainOnly) x += Card(L"&#xE8D2;", Str(L"wNumbers"), L"", Toggle(p + L"Numbers", flag(L"numbers", false)));
                    x += Card(L"&#xE7A8;", Str(L"wMarks"), L"", Combo(p + L"Marks", opt(L"marks"), { { L"", Str(L"wMarksAll") }, { L"hours", Str(L"wMarksHours") }, { L"none", Str(L"wMarksNone") } }));
                }
                {
                    Need need(analog, NeedPick(L"wFace", Str(L"wDigital")));
                    x += Card(L"&#xE8DD;", Str(L"wWeight"), L"", Combo(p + L"Weight", opt(L"weight"), { { L"light", Str(L"wWeightLight") }, { L"regular", Str(L"wWeightRegular") }, { L"", Str(L"wWeightSemibold") }, { L"bold", Str(L"wWeightBold") } }));
                    Need room(size == L"s", NeedPick(L"wSize", Either(Str(L"wSizeM"), Str(L"wSizeL"))));
                    x += Card(L"&#xE8E3;", Str(L"wAlign"), L"", Combo(p + L"Align", opt(L"align"), { { L"left", Str(L"wAlignLeft") }, { L"", Str(L"wAlignCenter") }, { L"right", Str(L"wAlignRight") } }));
                }
            }
            else if (kind == L"weather")
            {
                // One choice for all of how it looks: as the other widgets, Microsoft's card, a realistic sky, glass, or
                // each weather by itself. Under it only what does something there.
                const std::wstring style = onGlass ? std::wstring(opt(L"theme")) : each ? L"each" : !opt(L"look").empty() ? std::wstring(opt(L"look")) : std::wstring(opt(L"theme"));
                Need ground(!background, NeedOn(L"wBg"));
                auto head = Card(L"&#xE771;", Str(L"lookStyle"), L"", Combo(p + L"WxStyle", style, { { L"", Str(L"wStyleAll") }, { L"windows", Str(L"style_windows") }, { L"real", Str(L"wWxReal") }, { L"glass", Str(L"style_glass") }, { L"each", Str(L"wWxEach") } }));
                std::wstring picks;
                if ((each && !onGlass) || g.indexing)
                    for (size_t i = 0; i < std::size(kWeathers); i++)
                        picks += Card(WeatherIcon(i), Str((std::wstring(L"wWx_") + kWeathers[i]).c_str()), L"", Combo(p + kWeathers[i], opt(kWeathers[i]), { { L"", Str(L"colorAuto") }, { L"real", Str(L"wWxReal") } }));
                if (onGlass || g.indexing) picks += toneCard();
                {
                    // (Clear glass has no sky behind it.)
                    Need tone(clearGlass, NeedNot(L"widgetTone", Str(L"widgetToneClear")));
                    picks += Card(L"&#xE706;", Str(L"wSky"), Str(L"wSkyDesc"), Toggle(p + L"Sky", flag(L"sky", true)));
                }
                if ((skies && !onGlass) || g.indexing)
                {
                    picks += Card(L"&#xE8D2;", Str(L"wTextStyle"), L"",
                                  Combo(p + L"TextStyle", opt(L"textstyle") == L"solid" ? L"solid" : L"liquid", { { L"solid", Str(L"wTextSolid") }, { L"liquid", Str(L"wTextLiquid") } }));
                    picks += Card(L"&#xE945;", Str(L"wEffects"), Str(L"wEffectsDesc"), Toggle(p + L"Effects", flag(L"effects", true)));
                }
                x += WithOptions(std::move(head), std::move(picks), true);
            }
            else if (kind == L"calendar")
            {
                Need need(!month, NeedPick(L"wSize", Str(L"wSizeL")));
                Need list(onGlass && size == L"m", NeedPick(L"wSize", Either(Str(L"wSizeS"), Str(L"wSizeL"))));
                x += Card(L"&#xE790;", Str(L"wRed"), L"", Toggle(p + L"Red", flag(L"redDays", false)));
            }
            else if (photos)
            {
                auto frame = Card(L"&#xEB9F;", Str(L"wFrame"), L"", Combo(p + L"Frame", opt(L"frame"), { { L"", Str(L"wFrameNone") }, { L"print", Str(L"wFramePrint") }, { L"glass", Str(L"wFrameGlass") } }));
                x += WithOptions(std::move(frame), corners());
                x += Card(L"&#xE9A6;", Str(L"wFit"), L"", Combo(p + L"Fit", opt(L"fit"), { { L"", Str(L"wFitFill") }, { L"fit", Str(L"wFitFit") } }));
                x += Card(L"&#xE8EC;", Str(L"wCaption"), L"", Toggle(p + L"Caption", flag(L"caption", false)));
            }
            else if (kind == L"notes")
            {
                auto style = Card(L"&#xE70B;", Str(L"wNoteStyle"), sticky ? Str(L"wNoteStyleDesc") : L"", Combo(p + L"NoteStyle", opt(L"notestyle"), { { L"", Str(L"wNotePlain") }, { L"sticky", Str(L"wNoteSticky") }, { L"lined", Str(L"wNoteLined") } }));
                std::wstring paper;
                {
                    Need need(!sticky, NeedPick(L"wNoteStyle", Str(L"wNoteSticky")));
                    paper = Card(L"&#xE790;", Str(L"wPaper"), L"", Combo(p + L"Paper", opt(L"paper"), { { L"", Str(L"wPaperYellow") }, { L"orange", Str(L"wPaperOrange") }, { L"pink", Str(L"wPaperPink") }, { L"purple", Str(L"wPaperPurple") }, { L"blue", Str(L"wPaperBlue") }, { L"green", Str(L"wPaperGreen") } }));
                    // (Any other note has its corners with its background.)
                    if (sticky) paper += corners();
                }
                x += WithOptions(std::move(style), std::move(paper));
                x += Card(L"&#xE8E9;", Str(L"wFSize"), L"", NumSlider(p + L"FSize", o.GetNamedNumber(L"fsize", 14), 10, 28, 1, L"px", o.GetNamedNumber(L"fsizeDef", 14)));
                x += Card(L"&#xE8DD;", Str(L"wWeight"), L"", Combo(p + L"Weight", opt(L"weight"), { { L"light", Str(L"wWeightLight") }, { L"", Str(L"wWeightRegular") }, { L"semibold", Str(L"wWeightSemibold") }, { L"bold", Str(L"wWeightBold") } }));
                x += Card(L"&#xE8E3;", Str(L"wAlign"), L"", Combo(p + L"Align", opt(L"align"), { { L"", Str(L"wAlignLeft") }, { L"center", Str(L"wAlignCenter") }, { L"right", Str(L"wAlignRight") } }));
            }
            else if (kind == L"github")
            {
                // (Three settings of their own. The widget stays as large as it is, so each goes as far as
                // the others leave room.)
                auto c = o.GetNamedObject(L"contributions", JsonObject());
                auto num = [&](const wchar_t* key, double or_) { return c.GetNamedNumber(key, or_); };
                Need need(!o.GetNamedBoolean(L"githubTokenSet", false), Str(L"wGithubNeedToken"));
                x += Card(L"&#xE787;", Str(L"wGithubRange"), Str(L"wGithubRangeDesc"), NumSlider(p + L"WeeksBack", num(L"weeks", 52), num(L"weeksMin", 2), num(L"weeksMax", 52), 1, L"", num(L"weeksMax", 52)));
                x += Card(L"&#xE80A;", Str(L"wGithubSquares"), Str(L"wGithubSquaresDesc"), NumSlider(p + L"Squares", num(L"size", 5), num(L"sizeMin", 4), num(L"sizeMax", 24), 1, L"px", num(L"sizeDef", 5)));
                x += Card(L"&#xE740;", Str(L"wGithubGap"), L"", NumSlider(p + L"SquareGap", num(L"gap", 1), 0, num(L"gapMax", 6), 1, L"px", num(L"gapDef", 1)));
            }
            else if (kind == L"system")
            {
                const bool alone = !reads(L"cpu") && !reads(L"gpu") && !reads(L"mem") && !reads(L"net");
                {
                    // (The network's is the same until it has its own.)
                    Need need(!reads(L"cpu") && !(sys.GetNamedBoolean(L"netLine", false) && reads(L"net") && opt(L"netcolor").empty()), NeedOn(L"wShowCpu"));
                    x += Card(L"&#xE950;", Str(L"wCpuColor"), L"", PaletteBox(p + L"CpuColor", opt(L"cpucolor")));
                }
                if (cards.Size())
                {
                    Need need(!reads(L"gpu"), NeedOn(L"wShowGpu"));
                    x += Card(L"&#xE7F4;", Str(L"wGpuColor"), L"", PaletteBox(p + L"GpuColor", opt(L"gpucolor")));
                }
                {
                    Need need(!reads(L"mem"), NeedOn(L"wShowMem"));
                    x += Card(L"&#xE964;", Str(L"wMemColor"), L"", PaletteBox(p + L"MemColor", opt(L"memcolor")));
                }
                {
                    Need need(!disk && !alone, NeedPick(L"wSize", Either(Str(L"wSizeM"), Str(L"wSizeL"))));
                    Need need1(!reads(L"disk"), NeedOn(L"wShowDisk"));
                    x += Card(L"&#xEDA2;", Str(L"wDiskColor"), L"", PaletteBox(p + L"DiskColor", opt(L"diskcolor")));
                }
                {
                    Need need(!sys.GetNamedBoolean(L"netLine", false), NeedPick(L"wSize", Str(L"wSizeL")));
                    Need need1(!reads(L"net"), NeedOn(L"wShowNet"));
                    x += Card(L"&#xE968;", Str(L"wNetColor"), Str(L"wNetColorDesc"), PaletteBox(p + L"NetColor", opt(L"netcolor")));
                }
            }
            // Its text: font, color, accent (what has one: the calendar's today, a hand's seconds).
            if (kind != L"photos")
            {
                {
                    Need need(analog && !onGlass && !flag(L"numbers", false) && !flag(L"date", true) && opt(L"tz").empty(), NeedOn(L"wNumbers"));
                    x += Card(L"&#xE8D2;", Str(L"wFont"), L"", FontBox(p + L"Font", opt(L"font")));
                }
                x += Card(L"&#xE8D3;", Str(L"wTextColor"), L"", PaletteBox(p + L"Text", opt(L"text")));
                // (The others have no icon beside a name.)
                for (auto k : { L"ai", L"bluetooth", L"controls", L"clipboard", L"screentime", L"github", L"stocks", L"system", L"notes", L"todo" })
                    if (kind == k && plainOnly)
                        x += Card(L"&#xE790;", Str(L"wIconColor"), L"", IconColorBox(p + L"IconColor", opt(L"iconcolor"), true));
                const bool dialAccent = analog && (flag(L"seconds", true) || opt(L"marks") != L"none" || accentGlass);
                // (The others have nothing in it.)
                if (kind == L"calendar" || kind == L"clock" || kind == L"todo" || media)
                {
                    Need face(kind == L"clock" && !analog, NeedPick(L"wFace", Str(L"wAnalog")));
                    Need hand(kind == L"clock" && !dialAccent, NeedOn(L"wSecondsHand"));
                    Need bar(media && !mediaAccent, NeedOn(L"wShowProgress"));
                    x += Card(L"&#xE790;", Str(L"wAccent"), L"", PaletteBox(p + L"Accent", opt(L"accent")));
                }
                if (media && plainOnly)
                    {
                        Need need(!mediaAccent, NeedOn(L"wShowProgress"));
                        Need need1(!opt(L"accent").empty(), NeedPick(L"wAccent", Str(L"colorAuto")));
                        x += Card(L"&#xE790;", Str(L"wMediaArtAccent"), Str(L"wMediaArtAccentDesc"), Toggle(p + L"ArtAccent", flag(L"artaccent", true)));
                    }
            }
            if (!photos)
            {
                Need paper(sticky, NeedNot(L"wNoteStyle", Str(L"wNoteSticky")));
                auto header = Card(L"&#xE771;", Str(L"wBg"), L"", Toggle(p + L"Bg", background));
                std::wstring surface;
                {
                    Need need(!background, NeedOn(L"wBg"));
                    if (!sticky) surface += corners();
                    const bool noSky = kind == L"weather" && clearGlass;
                    // (Its color shows where no sky is over it. A cover is over it only while there is one: what the
                    // widget is without can be chosen all the same.)
                    bool cover = false;
                    std::wstring colorNeeds = kind == L"weather" && flag(L"sky", true) && !noSky ? NeedOff(L"wSky") : L"";
                    if (media)
                    {
                        const bool glass = mode == L"glass";
                        cover = !glass;
                        surface += Card(L"&#xEB9F;", Str(L"wMediaBackdrop"), L"", Combo(p + L"ArtBackdrop", mode,
                                   { { L"cover", Str(L"wMediaBackdropBlur") }, { L"colors", Str(L"wMediaBackdropColors") }, { L"glass", Str(L"wMediaBackdropGlass") } }));
                        {
                            Need cover(glass, NeedNot(L"wMediaBackdrop", Str(L"wMediaBackdropGlass")));
                            Need clear(opacity <= 0, NeedBelow(L"transparency"));
                            surface += Card(L"&#xE790;", Str(L"wMediaArtStrength"), L"", NumSlider(p + L"ArtStrength", strength,
                                            0, 100, 5, L"%", o.GetNamedNumber(L"artstrengthDef", 80)));
                        }
                        {
                            Need cover(mode != L"cover", NeedPick(L"wMediaBackdrop", Str(L"wMediaBackdropBlur")));
                            Need clear(opacity <= 0, NeedBelow(L"transparency"));
                            Need faint(strength <= 0, NeedAbove(L"wMediaArtStrength"));
                            surface += Card(L"&#xE8B9;", Str(L"wMediaArtBlur"), L"", NumSlider(p + L"ArtBlur", o.GetNamedNumber(L"artblur", 25),
                                            0, 60, 5, L"px", o.GetNamedNumber(L"artblurDef", 25)));
                        }
                    }
                    // (A card on the sidebar is made of nothing: only a color shows there.)
                    const bool onSide = flag(L"onSide", false);
                    // (Microsoft's weather card is one color, with nothing behind it.)
                    const bool solid = kind == L"weather" && flag(L"sky", true) && (!skies || onGlass) && !noSky;
                    // (Under the weather's colors nothing of the glass can be seen.)
                    const bool under = onGlass && solid && !g.indexing;
                    if (flag(L"canBlur", true) && plainOnly)
                    {
                        Need need2(!colorNeeds.empty() || onSide, onSide ? Str(L"wOnSide") : colorNeeds);
                        surface += MaterialCard(p + L"Material", o.GetNamedString(L"material", L"").c_str(), true, cover ? L"wMediaIdle" : L"materialDesc");
                    }
                    // (Windows' materials have no transparency or blur to choose. Under a sky or a cover there
                    // is glass whatever is chosen.)
                    const bool numbers = !solid && !onSide && (cover || !flag(L"canBlur", true) || !colorNeeds.empty() || o.GetNamedString(L"material", L"") == L"custom");
                    if (!numbers && !solid)
                    {
                        Need need3(onSide, Str(L"wOnSide"));
                        surface += ClearCard(p + L"Clear", o);
                    }
                    if (!under) surface += StyleCards(p, panelStyle, g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedObject(L"default", JsonObject()),
                                          true, numbers && flag(L"canBlur", true), colorNeeds, numbers, cover ? Str(L"wMediaIdle") : std::wstring());
                }
                x += WithOptions(std::move(header), std::move(surface));
            }
            // Without a panel the shadow belongs to the content itself.
            if (flag(L"canShadow", true))
                x += Card(L"&#xE81E;", Str(L"wShadow"), L"", Toggle(p + L"Shadow", flag(L"shadow", true)));
            x += Section(Str(L"bsBehavior"));
            auto animation = Card(L"&#xE768;", Str(L"wAnim"), Str(L"wAnimDesc"), Toggle(p + L"Anim", flag(L"anim", true)));
            std::wstring transition;
            if (photos)
            {
                auto effect = opt(L"transition");
                auto choices = flag(L"anim", true)
                    ? Combo(p + L"Transition", effect, { { L"", Str(L"wTrFade") }, { L"slide", Str(L"wTrSlide") }, { L"zoom", Str(L"wTrZoom") }, { L"flip", Str(L"wTrFlip") }, { L"kenburns", Str(L"wTrKen") }, { L"none", Str(L"wTrNone") } })
                    : Combo(p + L"Transition", effect == L"none" ? effect : L"", { { L"", Str(L"wTrFade") }, { L"none", Str(L"wTrNone") } });
                transition = Card(L"&#xE8AB;", Str(L"wTransition"), L"", choices);
            }
            x += WithOptions(std::move(animation), std::move(transition));

            bool side = o.GetNamedBoolean(L"inSidebar", false);
            x += Card(L"&#xE8A0;", Str(L"wInSide"), L"", Toggle(p + L"Side", side));
            {
                Need need(side, NeedOff(L"wInSide"));
                x += Card(L"&#xE72E;", Str(L"wLock"), L"", Toggle(p + L"Lock", locked));
                x += Card(L"&#xE7B3;", Str(L"bsStay"), Str(L"wStayDesc"), Toggle(p + L"Stay", opt(L"stayVisible") == L"1"));
            }
            x += Card(L"&#xE74D;", Str(L"wRemove"), L"", Btn(p + L"Remove", Str(L"wRemoveButton")));
            return x;
        }

        std::wstring PageWidgetFace()
        {
            if (auto o = FaceWidgetData()) return WidgetCards(o, true);
            return Note(Str(L"wNone"));
        }

        // Widgets: add one, each one's options, and the calendar's holidays and events.
        // Settings › Desktop › Widgets › Data sources: where the weather and the prices come from, and the key
        // of a stock source that needs one (a sign-up link next to it).
        // A key is typed in here and never shown again, as the token of the GitHub widget.
        std::wstring KeyField()
        {
            return L"<StackPanel Spacing=\"6\" HorizontalAlignment=\"Right\"><PasswordBox x:Name=\"SrcKey\" PasswordRevealMode=\"Hidden\" MaxLength=\"512\" Width=\"" + std::to_wstring(kCtlW) +
                   L"\" PlaceholderText=\"" + Str(L"wSrcKeyHint") + L"\" AutomationProperties.Name=\"" + Str(L"wSrcKey") + L"\"/>" + Btn(L"SrcKeySave", Str(L"wSrcKeySave"), false) + L"</StackPanel>";
        }

        std::wstring SourceCards(JsonObject const& s)
        {
            std::wstring wx = s.GetNamedString(L"weather", L"").c_str(), st = s.GetNamedString(L"stocks", L"").c_str();
            std::wstring head = Section(Str(L"wSrcHead"));
            head.insert(head.find(L' ') + 1, L"x:Name=\"SrcHead\" ");
            std::wstring x = head + Note(Str(L"wSrcNote"));
            x += Card(L"&#xE706;", Str(L"wSrcWeather"), Str(wx == L"metno" ? L"wSrcMetDesc" : wx == L"custom" ? L"wSrcCustomDesc" : wx == L"openmeteo" ? L"wSrcMeteoDesc" : L"wSrcMsnDesc"),
                      Combo(L"SrcWeather", wx, { { L"", L"MSN" }, { L"openmeteo", L"Open-Meteo" }, { L"metno", Str(L"wSrcMet") }, { L"custom", Str(L"wSrcCustom") } }));
            {
                Need need(wx != L"custom", NeedPick(L"wSrcWeather", Str(L"wSrcCustom")));
                std::wstring url = s.GetNamedString(L"weatherUrl", L"").c_str();
                x += Card(L"&#xE774;", Str(L"wSrcUrl"), Str(L"wSrcUrlDesc"), TextField(L"SrcWeatherUrl", Esc(url), L"https://meteo.example.com"));
                if (wx == L"custom" && !url.empty() && !s.GetNamedBoolean(L"weatherUrlOk", true))
                    x += L"<InfoBar IsOpen=\"True\" IsClosable=\"False\" Severity=\"Warning\" Message=\"" + Str(L"wSrcUrlBad") + L"\"/>";
            }
            x += Card(L"&#xE9D2;", Str(L"wSrcStocks"), Str(st == L"twelvedata" ? L"wSrcTwelveDesc" : st == L"finnhub" ? L"wSrcFinnhubDesc" : st == L"yahoo" ? L"wSrcYahooDesc" : L"wSrcNoneDesc"),
                      Combo(L"SrcStocks", st, { { L"", Str(L"wSrcNone") }, { L"twelvedata", L"Twelve Data" }, { L"finnhub", L"Finnhub" }, { L"yahoo", L"Yahoo Finance" } }));
            {
                bool td = st == L"twelvedata", keyed = td || st == L"finnhub";
                Need need(!keyed, NeedPick(L"wSrcStocks", Either(L"Twelve Data", L"Finnhub")));
                x += Card(L"&#xE8D7;", Str(L"wSrcKey"), keyed ? Str(td ? L"wSrcKeyTwelve" : L"wSrcKeyFinnhub") : std::wstring(), KeyField());
                if (keyed && s.GetNamedBoolean(L"keySet", false))
                    x += Card(L"&#xE73E;", Str(L"wSrcKeySaved"), L"", Btn(L"SrcKeyRemove", Str(L"wSrcKeyRemove")));
                if (keyed) x += Card(L"", Str(L"wSrcGetKey"), Str(L"wSrcGetKeyDesc"),
                          std::wstring(L"<HyperlinkButton AutomationProperties.Name=\"") + Str(L"wSrcGetKey") + L": " + (td ? L"twelvedata.com" : L"finnhub.io") + L"\" Content=\"" + (td ? L"twelvedata.com" : L"finnhub.io") + L"\" NavigateUri=\"" + (td ? L"https://twelvedata.com/register" : L"https://finnhub.io/register") + L"\"/>");
            }
            return x;
        }

        // Desktop › Widget sidebar.
        std::wstring PageSidebar()
        {
            auto s = g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedObject(L"sidebar", JsonObject());
            auto x = WSidebar(s);
            Need need(!s.GetNamedBoolean(L"on", false), NeedOn(L"wSideOn"));
            return x + SidebarAppearance();
        }

        std::wstring PageWidgets()
        {
            auto wd = g.data.GetNamedObject(L"widgets", JsonObject());
            auto list = wd.GetNamedArray(L"list", JsonArray());
            std::wstring x = Card(L"&#xECA5;", Str(L"wGallery"), L"", Btn(L"OpenGallery", Str(L"wGalleryBtn"), true, true));
            // Also reachable from Desktop, next to Widgets.
            {
                auto sb = wd.GetNamedObject(L"sidebar", JsonObject());
                std::wstring desc = sb.GetNamedBoolean(L"on", false) ? Fill(Str(L"wSideLinkOn"), L"{n}", std::to_wstring((long long)sb.GetNamedNumber(L"count", 0))) : Str(L"wSideLinkOff");
                x += Card(L"&#xE8A0;", Str(L"pageSidebar"), desc, Btn(L"GoSidebar", Str(L"wSideLinkBtn")));
            }
            x += Section(Str(L"wYours"));
            if (list.Size() == 0) x += Note(Str(L"wNone"));
            bool anyCal = false;
            for (auto const& v : list)
            {
                auto o = v.GetObject();
                anyCal |= o.GetNamedString(L"kind", L"") == L"calendar";
                x += WidgetCards(o, false);
            }
            x += Section(Str(L"wDefaults"));
            const bool allGlass = g.data.GetNamedObject(L"deskStyle", JsonObject()).GetNamedBoolean(L"widgets", false);
            x += Card(L"&#xE771;", Str(L"lookStyle"), L"", Combo(L"WidgetTheme", allGlass ? L"glass" : L"windows",
                                                                { { L"windows", Str(L"style_windows") }, { L"glass", Str(L"style_glass") } }));
            x += Card(L"&#xE8A9;", Str(L"wMatchBoxes"), Str(L"wMatchBoxesDesc"), Toggle(L"WidgetMatchBoxes", wd.GetNamedBoolean(L"matchBoxes", false)));
            {
                // (Glass has no icons beside the names.)
                Need need(allGlass, NeedPick(L"lookStyle", Str(L"style_windows")));
                x += Card(L"&#xE790;", Str(L"wIconColor"), L"", IconColorBox(L"WidgetIconColor", wd.GetNamedString(L"iconColor", L"").c_str(), false));
            }
            {
                Need need(wd.GetNamedBoolean(L"matchBoxes", false), NeedOff(L"wMatchBoxes"));
                if (!allGlass || g.indexing) x += MaterialCard(L"WidgetMaterial", wd.GetNamedString(L"material", L"").c_str(), false);
                x += ClearCard(L"WidgetClear", wd);
            }
            // (It tints glass; Windows' materials are as they are.)
            bool anyGlass = wd.GetNamedString(L"material", L"") == L"custom";
            for (auto const& v : list) anyGlass |= v.GetObject().GetNamedString(L"material", L"") == L"custom";
            if (!allGlass || anyGlass || g.indexing)
            {
                Need glassy(!anyGlass, NeedPick(L"material", Str(L"materialOwn")));
                x += Card(L"&#xE790;", Str(L"wAccentGlass"), L"", Toggle(L"WidgetAccentGlass", wd.GetNamedBoolean(L"accentGlass", false)));
            }
            x += SourceCards(wd.GetNamedObject(L"sources", JsonObject()));
            auto cal = wd.GetNamedObject(L"calendar", JsonObject());
            auto events = cal.GetNamedArray(L"events", JsonArray());
            if (!anyCal && events.Size() == 0) return x;
            x += Section(Str(L"wCalHead"));
            std::wstring hol = cal.GetNamedString(L"holidays", L"").c_str(), region = cal.GetNamedString(L"region", L"").c_str();
            std::wstring here = region == L"PL" ? Str(L"wHolPL") : region == L"US" ? Str(L"wHolUS") : Esc(region);
            x += Card(L"&#xE787;", Str(L"wHolidays"), Str(L"wHolidaysDesc"),
                      Combo(L"CalHolidays", hol, { { L"", Fill(Str(L"wHolRegion"), L"{r}", here) }, { L"PL", Str(L"wHolPL") }, { L"US", Str(L"wHolUS") }, { L"none", Str(L"wHolNone") } }));
            x += Section(Str(L"wEvents"));
            if (events.Size() == 0) x += Note(Str(L"wNoEvents"));
            for (uint32_t i = 0; i < events.Size(); i++)
            {
                auto e = events.GetObjectAt(i);
                bool yearly = e.GetNamedBoolean(L"yearly", false);
                std::wstring when = EventDay(e.GetNamedString(L"date", L"").c_str(), yearly);
                std::wstring tm = e.GetNamedString(L"time", L"").c_str();
                if (!tm.empty()) when += L"  \x00B7  " + TimeText(tm);
                when = Esc(when);
                std::wstring repeat = yearly ? L"wYearly" : e.GetNamedString(L"repeat", L"") == L"week" ? L"wEventWeek" : e.GetNamedString(L"repeat", L"") == L"month" ? L"wEventMonth" : L"";
                if (!repeat.empty()) when += L"  \x00B7  " + Str(repeat.c_str());
                x += Card(!repeat.empty() ? L"&#xE8EE;" : L"&#xE787;", Esc(std::wstring(e.GetNamedString(L"title", L"").c_str())), when, IconButton(L"CalDel" + std::to_wstring(i), L"&#xE74D;", Str(L"wEventDel"), true));
            }
            // A new event: what, the day, the time if it has one, and whether it comes back.
            x += L"<Border x:Name=\"CalAdd\" Style=\"{StaticResource DbxCardStyle}\" Margin=\"0,4,0,0\">"
                 L"<Grid RowSpacing=\"8\" ColumnSpacing=\"16\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                 L"<Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>"
                 L"<FontIcon Glyph=\"&#xE710;\" FontSize=\"20\" Margin=\"2,0,4,0\" VerticalAlignment=\"Center\"/>"
                 L"<TextBox x:Name=\"CalTitle\" Grid.Column=\"1\" PlaceholderText=\"" + Str(L"wEventTitle") + L"\" AutomationProperties.Name=\"" + Str(L"wEventTitle") + L"\"/>"
                 L"<Grid Grid.Column=\"2\">" + Btn(L"CalAddBtn", Str(L"wEventAdd"), true, false) + L"</Grid>"
                 L"<Grid Tag=\"Flow\" Grid.Row=\"1\" Grid.Column=\"1\" Grid.ColumnSpan=\"2\" ColumnSpacing=\"8\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                 L"<Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>"
                 L"<CalendarDatePicker x:Name=\"CalDate\" PlaceholderText=\"" + Str(L"wEventDate") + L"\" MinWidth=\"170\" AutomationProperties.Name=\"" + Str(L"wEventDate") + L"\"/>"
                 L"<TimePicker x:Name=\"CalTime\" Grid.Column=\"1\" MinWidth=\"0\" AutomationProperties.Name=\"" + Str(L"wEventTime") + L"\"/>"
                 L"<ComboBox x:Name=\"CalRepeat\" Grid.Column=\"2\" MinWidth=\"130\" SelectedIndex=\"0\" AutomationProperties.Name=\"" + Str(L"wEventRepeat") + L"\">"
                 L"<ComboBoxItem Tag=\"\" Content=\"" + Str(L"wEventOnce") + L"\"/><ComboBoxItem Tag=\"week\" Content=\"" + Str(L"wEventWeek") + L"\"/><ComboBoxItem Tag=\"month\" Content=\"" + Str(L"wEventMonth") +
                 L"\"/><ComboBoxItem Tag=\"year\" Content=\"" + Str(L"wYearly") + L"\"/></ComboBox></Grid></Grid></Border>";
            return x;
        }

        std::wstring Argb(double a, const wchar_t* rgb);

        // Box color themes: the menus' palettes (not Windows' own or the plain tints, which the
        // basic colors are) as boxes: their base as the glass, their text as the titles.
        bool BoxThemeOk(JsonObject const& p)
        {
            std::wstring id = p.GetNamedString(L"id", L"").c_str();
            auto roles = p.GetNamedObject(L"roles", JsonObject());
            return id != L"windows" && id != L"ctp-auto" && id.rfind(L"plain-", 0) != 0 && roles.GetNamedString(L"bg", L"").size() == 7 && roles.GetNamedString(L"text", L"").size() == 7;
        }

        // A single list for original, named, basic and hand-picked colors. Only the
        // selected item changes when a palette changes, keeping keyboard focus in place.
        std::wstring BoxPalette(JsonObject const& lk, JsonObject const& def)
        {
            std::wstring bg = def.GetNamedString(L"color", L"").c_str(), tx = def.GetNamedString(L"title", L"").c_str();
            std::wstring pick = lk.GetNamedBoolean(L"original", true) ? L"original" : bg;
            std::vector<Swatch> rows{ { L"original", Mark(L"&#xE777;"), Str(L"boxOriginal") } };
            for (auto const& v : g.data.GetNamedObject(L"menu", JsonObject()).GetNamedArray(L"palettes", JsonArray()))
            {
                auto p = v.GetObject();
                if (!BoxThemeOk(p)) continue;
                auto r = p.GetNamedObject(L"roles");
                std::wstring id = p.GetNamedString(L"id").c_str(), base = r.GetNamedString(L"bg").c_str(), text = r.GetNamedString(L"text").c_str();
                if (_wcsicmp(bg.c_str(), base.c_str()) == 0 && _wcsicmp(tx.c_str(), text.c_str()) == 0) pick = id;
                rows.push_back({ id, PaletteDots(r), Str((L"mpal_" + id).c_str()) });
            }
            rows.push_back(AutoSwatch());
            for (auto const& sw : BoxSwatches()) rows.push_back(sw);
            lk.SetNamedValue(L"palettePick", JsonValue::CreateStringValue(pick));
            return ColorField(L"BoxPalette", pick, rows);
        }

        std::wstring PageRules()
        {
            auto so = g.data.GetNamedObject(L"sorting", JsonObject());
            bool anyTarget = g.data.GetNamedArray(L"targets", JsonArray()).Size() > 0;
            std::wstring x;
            // Without rules, Sort now makes boxes by type (with a rule for each) instead of doing nothing.
            bool none = so.GetNamedArray(L"rules", JsonArray()).Size() == 0;
            x += Card(L"&#xE8CB;", Str(none ? L"sortTemplate" : L"sortNow"), Str(none ? L"sortTemplateDesc" : L"sortNowDesc"), Btn(L"SortNow", Str(none ? L"sortTemplateButton" : L"sortNowButton"), true, true));
            x += Card(L"&#xE72E;", Str(L"keepSorted"), Str(L"keepSortedDesc"), Toggle(L"KeepSorted", so.GetNamedBoolean(L"keep", false)));
            x += Card(L"&#xE8F4;", Str(L"newTo"), L"", TargetBox(L"NewTo", so.GetNamedNumber(L"newTo", 0), Str(L"newToNone")));
            x += Section(Str(L"rulesList"));
            auto rules = so.GetNamedArray(L"rules", JsonArray());
            if (rules.Size() == 0) x += Note(Str(L"noRules"));
            for (uint32_t i = 0; i < rules.Size(); i++) x += RuleCard(rules.GetObjectAt(i), i, rules.Size());
            x += AddButton(L"AddRule", Str(L"addRule"), anyTarget);
            return x;
        }

        std::wstring PageTabs()
        {
            auto tb = g.data.GetNamedObject(L"tabs", JsonObject());
            std::wstring x = LookLink(L"GoBoxLooks", L"pageStyles", L"tabStyleDesc");
            x += Card(L"&#xE7C9;", Str(L"tabHover"), L"", Toggle(L"TabHover", tb.GetNamedBoolean(L"hoverSwitch", false)));
            x += Card(L"&#xE71B;", Str(L"tabCombine"), L"", Toggle(L"TabCombine", tb.GetNamedBoolean(L"combine", true)));
            return x;
        }

        // A hex alpha + RGB brush string: "#AARRGGBB".
        std::wstring Argb(double a, const wchar_t* rgb)
        {
            wchar_t b[16]; swprintf_s(b, L"#%02X%s", (int)std::lround(std::clamp(a, 0.0, 1.0) * 255.0), rgb); return b;
        }

        // (A look's picture shows no tabs. Those are a separate choice.)
        std::wstring PresetPreview(JsonObject const& p)
        {
            std::wstring id = p.GetNamedString(L"id").c_str();
            return PictureTile(L"Preset_" + id, Str((L"preset_" + id).c_str()), L"look_" + id);
        }

        struct TabChoice { const wchar_t* id; const wchar_t* label; };
        constexpr TabChoice kTabChoices[] = { { L"windows", L"tabWindows" }, { L"underline", L"tabUnderline" }, { L"glass", L"tabGlass" } };

        std::wstring TabTile(TabChoice t)
        {
            return PictureTile(std::wstring(L"TabPick_") + t.id, Str(t.label), std::wstring(L"tab_") + t.id);
        }

        // The samples' icons (settings/apps, tools/art/gallery.py): real ones, as on the desktop.
        constexpr const wchar_t* kSampleApps[] = { L"photos", L"folder", L"notes", L"music", L"games" };

        std::wstring SelIcon(int i, double size, const std::wstring& name)
        {
            return L"<Border" + (name.empty() ? std::wstring() : L" x:Name=\"" + name + L"\"") + L" Width=\"" + Num(size) + L"\" Height=\"" + Num(size) +
                   L"\" HorizontalAlignment=\"Center\"><Image Source=\"ms-appx:///settings/apps/" + kSampleApps[i] + L".png\"/></Border>";
        }

        // Two boxes on the same backdrop. Their named parts are painted in place,
        // including while a slider is held.
        std::wstring BoxPreview()
        {
            std::wstring x = LR"(<Grid Margin="22,20" ColumnSpacing="18">
<Grid.ColumnDefinitions><ColumnDefinition Width="*" /><ColumnDefinition Width="*"/></Grid.ColumnDefinitions>)";
            for (int i = 0; i < 2; ++i)
            {
                auto n = std::to_wstring(i);
                // (As the desktop draws one: the page under the title, and the open tab a part of it. The
                // title's two parts beside the tab have a round corner there, the tab has two feet.)
                const std::wstring glyphs = L"FontFamily=\"Segoe Fluent Icons, Segoe MDL2 Assets\" FontSize=\"12\" VerticalAlignment=\"Center\"";
                x += L"<Grid Grid.Column=\"" + n + L"\" VerticalAlignment=\"Center\">" + Frost(L"SampleFrost" + n, L"8") + L"<Border x:Name=\"SampleBox" + n + L"\"><Grid><Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"*\"/></Grid.RowDefinitions>"
                     L"<Border Grid.Row=\"1\" x:Name=\"SamplePage" + n + L"\"/><Grid x:Name=\"SampleBand" + n + L"\">";
                if (!i)
                    x += L"<Border x:Name=\"SampleSegS\"><Grid><TextBlock x:Name=\"SampleSingle\" Margin=\"15,0,60,0\" TextTrimming=\"CharacterEllipsis\" VerticalAlignment=\"Center\" Text=\"" + Str(L"boxPreviewTitle") + L"\"/>"
                         L"<TextBlock x:Name=\"SampleButtons0\" HorizontalAlignment=\"Right\" Margin=\"0,0,14,0\" " + glyphs + L"/></Grid></Border>";
                else
                    x += L"<Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition x:Name=\"SampleTabCol\" Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                         L"<Border x:Name=\"SampleSegA\" Width=\"8\"/>"
                         L"<Border Grid.Column=\"2\" x:Name=\"SampleSegB\"><Grid x:Name=\"SampleRest\"><StackPanel x:Name=\"SampleOthers\" Orientation=\"Horizontal\"><TextBlock x:Name=\"SampleOther\" VerticalAlignment=\"Center\" Text=\"" + Str(L"previewTab2") + L"\"/>"
                         L"<TextBlock x:Name=\"SamplePlus\" Text=\"&#xE710;\" Margin=\"10,0,0,0\" " + glyphs + L"/></StackPanel>"
                         L"<TextBlock x:Name=\"SampleButtons1\" HorizontalAlignment=\"Right\" Margin=\"0,0,14,0\" " + glyphs + L"/></Grid></Border>"
                         L"<Border x:Name=\"SampleUnderTab\" Grid.Column=\"1\"/>"
                         L"<Border Grid.Column=\"1\" x:Name=\"SampleFill\"><TextBlock x:Name=\"SampleActive\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\" Text=\"" + Str(L"previewTab1") + L"\"/></Border>"
                         L"<Border Grid.Column=\"1\" x:Name=\"SampleIndicator\" Width=\"16\" Height=\"3\" CornerRadius=\"1.5\" VerticalAlignment=\"Bottom\"/>"
                         L"<Path Grid.Column=\"1\" x:Name=\"SampleFootA\" Data=\"M0,4 A4,4 0 0 0 4,0 L4,4 Z\" Width=\"4\" Height=\"4\" Margin=\"-4,0,0,0\" HorizontalAlignment=\"Left\" VerticalAlignment=\"Bottom\"/>"
                         L"<Path Grid.Column=\"1\" x:Name=\"SampleFootB\" Data=\"M4,4 A4,4 0 0 1 0,0 L0,4 Z\" Width=\"4\" Height=\"4\" Margin=\"0,0,-4,0\" HorizontalAlignment=\"Right\" VerticalAlignment=\"Bottom\"/>";
                x += L"</Grid><Viewbox Grid.Row=\"1\" Margin=\"8,14,8,14\" StretchDirection=\"DownOnly\"><StackPanel Orientation=\"Horizontal\" Spacing=\"6\">";
                for (int j = 0; j < 3; j++)
                    x += L"<StackPanel Width=\"68\" Spacing=\"5\">" + SelIcon((i ? 2 : 0) + j, 40, L"") + L"<TextBlock x:Name=\"SampleName" + n + std::to_wstring(j) + L"\" FontSize=\"12\" TextAlignment=\"Center\" TextTrimming=\"CharacterEllipsis\" Text=\"" +
                         Str((L"selS" + std::to_wstring((i ? 2 : 0) + j + 1)).c_str()) + L"\"/></StackPanel>";
                x += L"</StackPanel></Viewbox></Grid></Border></Grid>";
            }
            return PreviewBack(L"look", L"MinHeight=\"180\" AutomationProperties.AccessibilityView=\"Raw\"", x + L"</Grid>");
        }

        // The outlines there are, the one now chosen picked. (A look's own color, as Catppuccin's: shown as itself.)
        std::wstring OutlineBox(const std::wstring& name, const std::wstring& now)
        {
            std::wstring items;
            for (auto const& [tag, text] : std::initializer_list<std::pair<const wchar_t*, std::wstring>>{ { L"", Str(L"outlineFaint") }, { L"none", Str(L"outlineNone") }, { L"accent", Str(L"outlineAccent") }, { L"box", Str(L"outlineBox") }, { L"white", Str(L"outlineWhite") }, { L"black", Str(L"outlineBlack") } })
                items += Opt(tag, text, now == tag);
            if (now.size() == 7 && now[0] == L'#') items += Opt(now, Esc(now), true);
            return ComboOf(name, items);
        }

        // What a box has as all boxes do until it is changed here: its border, corners, title and tabs.
        std::wstring BoxLookCards(JsonObject const& lk, bool multi, bool liquid)
        {
            auto all = g.data.GetNamedObject(L"look", JsonObject());
            auto def = [&](const wchar_t* key, double d) { return all.GetNamedNumber(key, d); };
            Appearance layout;
            auto& x = layout.rows;
            layout.Customize(L"BsLookSurface", L"&#xE71A;", L"bsBorderGroup");
            std::wstring ol = lk.GetNamedString(L"outline", L"").c_str(), bar = lk.GetNamedString(L"titleBar", L"page").c_str();
            x += Card(L"&#xE71A;", Str(L"corners"), L"", NumSlider(L"BsRadius", lk.GetNamedNumber(L"radius", 8), 0, 24, 1, L"px", def(L"radius", 8)));
            x += Card(L"&#xE739;", Str(L"outline"), L"", OutlineBox(L"BsOutline", ol));
            {
                Need need(ol == L"none", NeedNot(L"outline", Str(L"outlineNone")));
                Need rim(ol.empty() && liquid, NeedNot(L"outline", Str(L"outlineFaint")));
                x += Card(L"&#xE7A8;", Str(L"outlineWidth"), L"", NumSlider(L"BsOutlineW", lk.GetNamedNumber(L"outlineW", 1.0), 0.5, 4, 0.5, L"px", def(L"outlineW", 1)));
            }
            layout.Customize(L"BsLookTitles", L"&#xE8E9;", L"boxTitleGroup");
            x += Card(L"&#xE737;", Str(L"titleBar"), L"",
                      Combo(L"BsBar", bar, { { L"page", Str(L"barPage") }, { L"band", Str(L"barBand") }, { L"solid", Str(L"barSolid") }, { L"clear", Str(L"barClear") } }));
            {
                Need need(bar != L"band", NeedPick(L"titleBar", Str(L"barBand")));
                x += Card(L"&#xE706;", Str(L"bandStrength"), L"", Percent(L"BsBand", lk.GetNamedNumber(L"band", 0.22), def(L"band", 0.22), 0, 60, 1));
            }
            if (!multi)
                x += Card(L"&#xE8E3;", Str(L"titleAlign"), L"", Combo(L"BsAlign", lk.GetNamedString(L"align", L"left").c_str(), { { L"center", Str(L"alignCenter") }, { L"left", Str(L"alignLeft") } }));
            x += Card(L"&#xE8E9;", Str(L"titleSize"), L"", NumSlider(L"BsTitleSize", lk.GetNamedNumber(L"titleSize", 12), 10, 22, 1, L"px", def(L"titleSize", 12)));
            x += Card(L"&#xE73F;", Str(L"compactTitle"), L"", Toggle(L"BsCompact", lk.GetNamedBoolean(L"compact", false)));
            x += Card(L"&#xE8D2;", Str(L"titleFont"), L"", FontBox(L"BsTitleFont", lk.GetNamedString(L"titleFont", L"").c_str()));
            x += Card(L"&#xE8DD;", Str(L"titleWeight"), L"",
                      Combo(L"BsTitleWeight", lk.GetNamedString(L"titleWeight", L"semibold").c_str(), { { L"light", Str(L"weightLight") }, { L"normal", Str(L"weightNormal") }, { L"semibold", Str(L"weightSemibold") }, { L"bold", Str(L"weightBold") } }));
            if (multi)
                x += Card(L"&#xE8F1;", Str(L"tabStyle"), L"",
                          Combo(L"BsTabStyle", lk.GetNamedString(L"tabStyle", L"windows").c_str(), { { L"windows", Str(L"tabWindows") }, { L"underline", Str(L"tabUnderline") }, { L"glass", Str(L"tabGlass") } })) +
                     Card(L"&#xE740;", Str(L"tabFill"), L"", Toggle(L"BsTabFill", lk.GetNamedBoolean(L"tabFill", false)));
            layout.Customize(L"BsLookControls", L"&#xE712;", L"boxControlsGroup");
            x += Card(L"&#xE712;", Str(L"titleButtons"), Str(L"titleButtonsDesc"), Toggle(L"BsTitleButtons", lk.GetNamedBoolean(L"titleButtons", false)));
            x += Card(L"&#xE710;", Str(L"buttonsAlways"), Str(L"buttonsAlwaysDesc"), Toggle(L"BsButtonsAlways", lk.GetNamedBoolean(L"buttonsAlways", true)));
            x += Card(L"&#xE7B3;", Str(L"titlesHover"), Str(L"titlesHoverDesc"), Toggle(L"BsTitlesHover", lk.GetNamedBoolean(L"titlesHover", false)));
            x += Card(L"&#xE8CB;", Str(L"scrollHover"), L"", Toggle(L"BsScrollHover", lk.GetNamedBoolean(L"scrollHover", false)));
            return layout.Finish() + Card(L"&#xE777;", Str(L"bsLookReset"), Str(L"bsLookResetDesc"), Btn(L"BsLookReset", Str(L"boxResetButton"), lk.GetNamedBoolean(L"own", false)));
        }

        // Everything on the desktop as usual, or all of it glass.
        constexpr const wchar_t* kDeskStyles[] = { L"windows", L"glass" };
        struct StylePart { const wchar_t* key; const wchar_t* title; const wchar_t* glyph; };
        constexpr StylePart kStyleParts[] = {
            { L"boxes", L"pageBoxes", L"&#xE8A9;" }, { L"widgets", L"pageWidgets", L"&#xECA5;" }, { L"search", L"styleSearch", L"&#xE721;" }, { L"menus", L"pageMenus", L"&#xE700;" },
            { L"icons", L"pageSelect", L"&#xE8B3;" },
        };

        std::wstring PageStyle()
        {
            auto st = g.data.GetNamedObject(L"deskStyle", JsonObject());
            std::vector<std::wstring> tiles;
            for (auto id : kDeskStyles) tiles.push_back(PictureTile(std::wstring(L"DeskStyle_") + id, Str((std::wstring(L"style_") + id).c_str()), std::wstring(L"style_") + id));
            std::wstring x = TileGrid(tiles, 2, 180);
            bool any = false;
            // (Selected icons are not made of it.)
            for (auto const& part : kStyleParts) any |= std::wstring_view(part.key) != L"icons" && st.GetNamedBoolean(part.key, false);
            {
                Need need(!any, NeedPick(L"pageStyle", Str(L"style_glass")));
                x += Card(L"&#xE81E;", Str(L"frost"), L"", FrostSlider(L"DeskFrost", 1 - st.GetNamedNumber(L"frost", 0.5), 0.5));
            }
            {
                Need need(!st.GetNamedBoolean(L"widgets", false), NeedOn(L"pageWidgets"));
                x += Card(L"&#xE790;", Str(L"widgetTone"), L"", Combo(L"DeskTone", st.GetNamedString(L"tone", L"").c_str(), { { L"", Str(L"widgetToneClear") }, { L"dark", Str(L"winThemeDark") }, { L"light", Str(L"winThemeLight") }, { L"auto", Str(L"widgetToneAuto") } }));
            }
            x += Section(Str(L"styleParts"));
            for (auto const& part : kStyleParts) x += Card(part.glyph, Str(part.title), L"", Toggle(std::wstring(L"DeskPart_") + part.key, st.GetNamedBoolean(part.key, false)));
            return x;
        }

        std::wstring PageLook()
        {
            auto lk = g.data.GetNamedObject(L"look", JsonObject()), def = g.data.GetNamedObject(L"default", JsonObject());
            std::wstring bar = lk.GetNamedString(L"titleBar", L"page").c_str(), align = lk.GetNamedString(L"align", L"left").c_str();
            Appearance layout;
            auto& x = layout.rows;
            x = BoxPreview() + Section(Str(L"lookStyle"));
            std::vector<std::wstring> tiles;
            for (auto const& v : lk.GetNamedArray(L"presets", JsonArray())) tiles.push_back(PresetPreview(v.GetObject()));
            x += TileGrid(tiles, 3, 125);
            x += Card(L"&#xE790;", Str(L"colorPalette"), L"", BoxPalette(lk, def));
            x += Section(Str(L"tabStyle"));
            tiles.clear();
            for (auto t : kTabChoices) tiles.push_back(TabTile(t));
            x += TileGrid(tiles, 3, 125);
            x += Card(L"&#xE740;", Str(L"tabFill"), L"", Toggle(L"TabFill", g.data.GetNamedObject(L"tabs", JsonObject()).GetNamedBoolean(L"fill", false)));
            layout.Customize(L"LookSurface", L"&#xE71A;", L"boxSurfaceGroup");
            std::wstring ol = lk.GetNamedString(L"outline", L"").c_str();
            const bool glass = def.GetNamedString(L"material", L"") == L"custom";
            x = MaterialCard(L"DefMaterial", def.GetNamedString(L"material", L"").c_str());
            x += ClearCard(L"DefClear", def);
            x += StyleCards(L"Def", def, g.data.GetNamedObject(L"defaults", JsonObject()).GetNamedObject(L"style", JsonObject()), false, glass, L"", glass);
            x += Card(L"&#xE71A;", Str(L"corners"), L"", NumSlider(L"LookRadius", lk.GetNamedNumber(L"radius", 8), 0, 24, 1, L"px", Def(L"look", L"radius", 8)));
            x += Card(L"&#xE739;", Str(L"outline"), L"",
                      OutlineBox(L"LookOutline", ol));
            {
                Need need(ol == L"none", NeedNot(L"outline", Str(L"outlineNone")));
                Need rim(ol.empty() && def.GetNamedString(L"material", L"") == L"liquid", NeedNot(L"outline", Str(L"outlineFaint")));
                x += Card(L"&#xE7A8;", Str(L"outlineWidth"), L"", NumSlider(L"LookOutlineW", lk.GetNamedNumber(L"outlineW", 1.0), 0.5, 4, 0.5, L"px", Def(L"look", L"outlineW", 1)));
            }
            layout.Customize(L"LookTitles", L"&#xE8E9;", L"boxTitleGroup");
            x += Card(L"&#xE737;", Str(L"titleBar"), L"",
                      Combo(L"LookBar", bar, { { L"page", Str(L"barPage") }, { L"band", Str(L"barBand") }, { L"solid", Str(L"barSolid") }, { L"clear", Str(L"barClear") } }));
            {
                Need need(bar != L"band", NeedPick(L"titleBar", Str(L"barBand")));
                x += Card(L"&#xE706;", Str(L"bandStrength"), L"", Percent(L"LookBand", lk.GetNamedNumber(L"band", 0.22), Def(L"look", L"band", 0.22), 0, 60, 1));
            }
            x += Card(L"&#xE8E3;", Str(L"titleAlign"), Str(L"titleAlignDesc"), Combo(L"LookAlign", align, { { L"center", Str(L"alignCenter") }, { L"left", Str(L"alignLeft") } }));
            x += Card(L"&#xE8E9;", Str(L"titleSize"), L"", NumSlider(L"LookSize", lk.GetNamedNumber(L"titleSize", 12), 10, 22, 1, L"px", Def(L"look", L"titleSize", 12)));
            x += Card(L"&#xE73F;", Str(L"compactTitle"), L"", Toggle(L"CompactTitle", lk.GetNamedBoolean(L"compact", false)));
            std::wstring font = lk.GetNamedString(L"titleFont", L"").c_str(), weight = lk.GetNamedString(L"titleWeight", L"semibold").c_str();
            x += Card(L"&#xE8D2;", Str(L"titleFont"), L"", FontBox(L"LookFont", font));
            x += Card(L"&#xE8DD;", Str(L"titleWeight"), L"",
                      Combo(L"LookWeight", weight, { { L"light", Str(L"weightLight") }, { L"normal", Str(L"weightNormal") }, { L"semibold", Str(L"weightSemibold") }, { L"bold", Str(L"weightBold") } }));
            layout.Customize(L"LookControls", L"&#xE712;", L"boxControlsGroup");
            x += Card(L"&#xE712;", Str(L"titleButtons"), Str(L"titleButtonsDesc"), Toggle(L"TitleButtons", lk.GetNamedBoolean(L"titleButtons", false)));
            x += Card(L"&#xE710;", Str(L"buttonsAlways"), Str(L"buttonsAlwaysDesc"), Toggle(L"ButtonsAlways", lk.GetNamedBoolean(L"buttonsAlways", true)));
            x += Card(L"&#xE7B3;", Str(L"titlesHover"), Str(L"titlesHoverDesc"), Toggle(L"TitlesHover", lk.GetNamedBoolean(L"titlesHover", false)));
            x += Card(L"&#xE8CB;", Str(L"scrollHover"), L"", Toggle(L"ScrollHover", lk.GetNamedBoolean(L"scrollHover", false)));
            auto page = layout.Finish();
            page += Card(L"&#xE8A9;", Str(L"lookBoxLink"), L"", Btn(L"GoBoxes", Str(L"pageBoxes")));
            page += Card(L"&#xE8B3;", Str(L"applyAll"), Str(L"applyAllDesc"), Btn(L"ApplyAll", Str(L"apply")));
            page += Card(L"&#xE777;", Str(L"boxReset"), Str(L"boxResetDesc"), Btn(L"LookReset", Str(L"boxResetButton")));
            return page;
        }

        std::wstring PageTouches()
        {
            auto ex = g.data.GetNamedObject(L"extras", JsonObject());
            Appearance layout;
            auto& x = layout.rows;
            x = Section(Str(L"lookInteraction"));
            x += Card(L"&#xE8CB;", Str(L"smoothScroll"), L"", Toggle(L"ExSmooth", ex.GetNamedBoolean(L"smoothScroll", true)));
            x += Card(L"&#xE80A;", Str(L"snap"), Str(L"snapDesc"), Toggle(L"ExSnap", ex.GetNamedBoolean(L"snap", true)));
            x += Card(L"&#xE8B3;", Str(L"dragCount"), L"", Toggle(L"ExCount", ex.GetNamedBoolean(L"dragCount", true)));
            layout.Customize(L"DesktopEffectsGrp", L"&#xE7F4;", L"navDesktop");
            auto a = g.data.GetNamedObject(L"above", JsonObject());
            auto az = g.data.GetNamedObject(L"az", JsonObject());
            auto app = g.data.GetNamedObject(L"app", JsonObject());
            x += Card(L"&#xE768;", Str(L"privacyFade"), Str(L"privacyFadeDesc"), Toggle(L"PrivacyFade", app.GetNamedBoolean(L"privacyFade", true)));
            x += Card(L"&#xE706;", Str(L"aboveDim"), L"", Toggle(L"AboveDim", a.GetNamedBoolean(L"dim", true)));
            x += Card(L"&#xE8EC;", Str(L"azTags"), Str(L"azTagsDesc"), Toggle(L"AzTags", az.GetNamedBoolean(L"letterTags", true)));
            layout.Customize(L"PageEffectsGrp", L"&#xE7C4;", L"pagesLook");
            auto p = g.data.GetNamedObject(L"pages", JsonObject());
            auto on = [&](const wchar_t* k) { return p.GetNamedBoolean(k, true); };
            Need need(!on(L"enabled"), NeedOn(L"pagesOn", L"pagePages"));
            x += Card(L"&#xE768;", Str(L"pagesAnimate"), Str(L"pagesAnimateDesc"), Toggle(L"PgAnimate", on(L"animate")));
            {
                Need slides(!on(L"animate"), NeedOn(L"pagesAnimate"));
                x += Card(L"&#xE945;", Str(L"pagesBounce"), L"", Toggle(L"PgBounce", on(L"bounce")));
            }
            x += Card(L"&#xE8EC;", Str(L"pagesShowName"), Str(L"pagesShowNameDesc"), Toggle(L"PgShowName", on(L"showName")));
            return layout.Finish();
        }

        std::wstring PageRollup()
        {
            auto ru = g.data.GetNamedObject(L"rollup", JsonObject());
            std::wstring rv = ru.GetNamedString(L"reveal", L"hover").c_str();
            std::wstring x = Card(L"&#xE70E;", Str(L"rollupEdges"), L"", Toggle(L"RollEdges", ru.GetNamedBoolean(L"edges", true)));
            x += Card(L"&#xE8B0;", Str(L"reveal"), Str(L"revealDesc"),
                      Combo(L"RollReveal", rv, { { L"hover", Str(L"revealHover") }, { L"delay", Str(L"revealDelay") }, { L"click", Str(L"revealClick") } }));
            x += Card(L"&#xE8B5;", Str(L"dblclick"), L"", Toggle(L"RollDbl", ru.GetNamedBoolean(L"doubleClick", true)));
            return x;
        }

        // ------------------------------------------------------------ Look > Selection
        // What the page shows is worked out here from the settings as sent by the core (`select`);
        // a change made here is put into them at once, so the sample follows a slider.
        JsonObject SelData() { return g.data.GetNamedObject(L"select", JsonObject()); }

        std::wstring AccentRgb()
        {
            auto c = winrt::Windows::UI::ViewManagement::UISettings().GetColorValue(winrt::Windows::UI::ViewManagement::UIColorType::Accent);
            wchar_t b[16]; swprintf_s(b, L"%02X%02X%02X", c.R, c.G, c.B); return b;
        }

        // A color setting as RRGGBB ("" for gray). "box" has no box here: the accent, as on the desktop.
        std::wstring SelRgb(const std::wstring& pick)
        {
            if (pick.empty()) return L"";
            return pick[0] == L'#' && pick.size() == 7 ? pick.substr(1) : AccentRgb();
        }

        // The mark of an icon pointed at or selected, as `paint_mark` (highlight.rs) draws it on
        // the desktop: fill and line as #AARRGGBB.
        struct SelMark { std::wstring fill, line; double width, radius; };
        bool SelApart(JsonObject const& s) { return s.GetNamedString(L"shape", L"") == L"apart"; }

        // The label behind a selected name: `rgb`, darker where white letters would be hard to read (`under_white`).
        std::wstring SelLabel(JsonObject const& s)
        {
            std::wstring rgb = SelRgb(s.GetNamedString(L"color", L"").c_str());
            if (rgb.empty()) return L"#FFDCDCDC";
            const long v = wcstol(rgb.c_str(), nullptr, 16);
            const double c[3] = { (v >> 16 & 255) / 255.0, (v >> 8 & 255) / 255.0, (v & 255) / 255.0 };
            auto lin = [](double s) { return s <= 0.04045 ? s / 12.92 : std::pow((s + 0.055) / 1.055, 2.4); };
            double k = 1;
            while (k > 0.2 && 1.05 / (0.2126 * lin(c[0] * k) + 0.7152 * lin(c[1] * k) + 0.0722 * lin(c[2] * k) + 0.05) < 4.5) k -= 0.01;
            wchar_t b[16];
            swprintf_s(b, L"#FF%02X%02X%02X", (int)std::lround(c[0] * k * 255), (int)std::lround(c[1] * k * 255), (int)std::lround(c[2] * k * 255));
            return b;
        }

        SelMark SelMarkOf(JsonObject const& s, bool selected, bool bright)
        {
            std::wstring color = s.GetNamedString(L"color", L"").c_str(), hover = s.GetNamedString(L"hoverColor", L"same").c_str();
            std::wstring rgb = SelRgb(selected || hover == L"same" ? color : hover);
            bool gray = rgb.empty();
            double a = selected ? s.GetNamedNumber(L"strength", 0.25) : s.GetNamedNumber(L"hover", 0.12) * (gray ? 0.125 / 0.12 : 1.0);
            if (selected && bright && s.GetNamedBoolean(L"brighten", true)) a += gray ? 0.075 : 0.08;
            std::wstring ol = s.GetNamedString(L"outline", L"none").c_str();
            bool line = ol == L"always" || (ol == L"selected" && selected);
            double la = !line ? 0.0 : gray ? (selected ? 0.376 : 0.226) : (selected ? 0.9 : 0.55);
            const wchar_t* c = gray ? L"FFFFFF" : rgb.c_str();
            const double width = line ? s.GetNamedNumber(L"outlineW", 1.0) : 0.0, radius = s.GetNamedNumber(L"radius", 8.0);
            // (`paint_mark_apart`: a shade behind the icon alone.)
            if (selected && SelApart(s)) return { Argb(a, L"000000"), Argb(line ? 0.24 : 0.0, L"FFFFFF"), width, radius };
            return { Argb(a, c), Argb(la, c), width, radius };
        }

        std::wstring IconSample()
        {
            std::wstring x = L"<Viewbox StretchDirection=\"DownOnly\" Margin=\"12\"><StackPanel Orientation=\"Horizontal\" Spacing=\"30\">";
            for (int i = 0; i < 5; ++i)
                x += L"<StackPanel Width=\"80\" Spacing=\"6\">" + SelIcon(i, 56, L"EffectIcon" + std::to_wstring(i)) + DesktopName(Str((L"selS" + std::to_wstring(i + 1)).c_str()), 13) + L"</StackPanel>";
            return PreviewBack(L"icons", L"MinHeight=\"180\" AutomationProperties.AccessibilityView=\"Raw\"", x + L"</StackPanel></Viewbox>");
        }

        std::wstring PageIcons()
        {
            auto ic = g.data.GetNamedObject(L"icons", JsonObject());
            Appearance layout;
            auto& x = layout.rows;
            x = IconSample() + Section(Str(L"lookStyle"));
            x += Card(L"&#xE790;", Str(L"tint"), L"", TintBox(L"IconTint", ic.GetNamedString(L"tint", L"").c_str(), false));
            const std::wstring tinted = NeedNot(L"tint", Str(L"tintNone"));
            {
                // (A box's own tint has this strength too.)
                Need need(!ic.GetNamedBoolean(L"tintUsed", true), tinted);
                x += Card(L"&#xE706;", Str(L"tintStrength"), Str(L"tintStrengthDesc"),
                          Percent(L"IconTintS", ic.GetNamedNumber(L"tintStrength", 1.0), Def(L"icons", L"tintStrength", 1.0), 10));
            }
            layout.Customize(L"IconScopeGrp", L"&#xE7F4;", L"lookIconScope");
            Need need(ic.GetNamedString(L"tint", L"").empty() && !ic.GetNamedBoolean(L"blend", false), tinted);
            x += Card(L"&#xE7F4;", Str(L"iconsDesktop"), L"", Toggle(L"IconDesk", ic.GetNamedBoolean(L"desktop", false)));
            return layout.Finish();
        }

        // A preset: an icon pointed at and one selected.
        std::wstring SelPresetPreview(JsonObject const& p)
        {
            std::wstring id = p.GetNamedString(L"id").c_str();
            auto item = [&](int i, bool selected)
            {
                auto m = SelMarkOf(p, selected, false);
                bool grow = !selected && p.GetNamedString(L"anim", L"") == L"grow";
                if (SelApart(p))
                {
                    auto name = DesktopName(Str((L"selS" + std::to_wstring(i + 1)).c_str()), 10.5);
                    auto on = [&](const std::wstring& s) { return selected ? s : std::wstring(); };
                    return L"<StackPanel Width=\"58\" Height=\"70\" Spacing=\"3\"><Grid Width=\"43\" Height=\"43\" Margin=\"0,2,0,0\">" +
                           on(L"<Border CornerRadius=\"" + Num(m.radius * 0.8) + L"\" Background=\"" + m.fill + L"\" BorderBrush=\"" + m.line + L"\" BorderThickness=\"" + Num(m.width) + L"\"/>") + SelIcon(i, 35, L"") +
                           L"</Grid><Grid HorizontalAlignment=\"Center\">" + on(L"<Border CornerRadius=\"" + Num(m.radius * 0.8) + L"\" Margin=\"-4,-1,-4,0\" Background=\"" + SelLabel(p) + L"\"/>") + name + L"</Grid></StackPanel>";
                }
                return L"<Grid Width=\"58\" Height=\"70\"><Border CornerRadius=\"" + Num(m.radius * 0.8) + L"\" Background=\"" + m.fill + L"\" BorderBrush=\"" + m.line + L"\" BorderThickness=\"" + Num(m.width) +
                       L"\"/><StackPanel VerticalAlignment=\"Center\" Spacing=\"3\">" + SelIcon(i, grow ? 38 : 35, L"") + DesktopName(Str((L"selS" + std::to_wstring(i + 1)).c_str()), 10.5) + L"</StackPanel></Grid>";
            };
            auto picture = L"<Viewbox StretchDirection=\"DownOnly\" Margin=\"6\"><StackPanel Orientation=\"Horizontal\" Spacing=\"5\">" +
                           item(1, false) + item(0, true) + L"</StackPanel></Viewbox>";
            return PresetTile(L"SelPreset_" + id, Str((L"selP_" + id).c_str()), picture, L"select");
        }

        std::wstring PageSelect()
        {
            auto s = SelData();
            auto pct = [&](const wchar_t* name, const wchar_t* key, double d) { return Percent(name, s.GetNamedNumber(key, d), Def(L"select", key, d), 0, 100, 1); };
            auto px = [&](const wchar_t* name, const wchar_t* key, double d, double mn, double mx, double step) { return NumSlider(name, s.GetNamedNumber(key, d), mn, mx, step, L"px", Def(L"select", key, d)); };
            Appearance layout;
            auto& x = layout.rows;
            std::wstring sample = L"<Viewbox StretchDirection=\"DownOnly\" Margin=\"8\"><StackPanel Orientation=\"Horizontal\" Spacing=\"8\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\">";
            for (int i = 0; i < 5; i++)
            {
                std::wstring n = std::to_wstring(i);
                auto label = Str((L"selS" + std::to_wstring(i + 1)).c_str());
                sample += L"<Button x:Name=\"SelItem" + n + L"\" AutomationProperties.Name=\"" + label + L"\" Style=\"{StaticResource DbxSampleButtonStyle}\"><Grid Width=\"92\" MinHeight=\"100\" Background=\"Transparent\"><Border x:Name=\"SelHov" + n + L"\" Opacity=\"0\"/><Border x:Name=\"SelOn" + n + L"\" Opacity=\"0\"/><StackPanel VerticalAlignment=\"Center\" Spacing=\"7\">" +
                     SelIcon(i, 48, L"SelIcon" + n) + L"<Grid HorizontalAlignment=\"Center\"><Border x:Name=\"SelName" + n + L"\" Opacity=\"0\" Margin=\"-5,-1,-5,0\"/>" + DesktopName(label, 12) + L"</Grid></StackPanel></Grid></Button>";
            }
            x = PreviewBack(L"select", L"x:Name=\"SelSample\" MinHeight=\"180\"", sample + L"</StackPanel></Viewbox>") + Caption(Str(L"selTry"), L"1,2,0,0");
            x += Section(Str(L"lookStyle"));
            std::vector<std::wstring> tiles;
            for (auto const& v : s.GetNamedArray(L"presets", JsonArray())) tiles.push_back(SelPresetPreview(v.GetObject()));
            x += TileGrid(tiles, (int)(std::max)(tiles.size(), (size_t)1), 112);
            std::wstring ol = s.GetNamedString(L"outline", L"none").c_str(), an = s.GetNamedString(L"anim", L"fade").c_str();
            layout.Customize(L"SelOnGrp", L"&#xE8B3;", L"selSecSel");
            x += Card(L"&#xE790;", Str(L"selColor"), L"", SelColorBox(L"SelColor", s.GetNamedString(L"color", L"").c_str(), false));
            x += Card(L"&#xE706;", Str(L"selStrength"), L"", pct(L"SelStrength", L"strength", 0.25));
            x += Card(L"&#xE7C9;", Str(L"selBright"), L"", Toggle(L"SelBright", s.GetNamedBoolean(L"brighten", true)));
            layout.Customize(L"SelOverGrp", L"&#xE7C9;", L"selSecHover");
            {
                Need need(s.GetNamedNumber(L"hover", 0.12) <= 0 && ol != L"always", NeedAbove(L"selHoverS"));
                x += Card(L"&#xE790;", Str(L"selHoverColor"), L"", SelColorBox(L"SelHoverColor", s.GetNamedString(L"hoverColor", L"same").c_str(), true));
            }
            x += Card(L"&#xE706;", Str(L"selHoverS"), L"", pct(L"SelHover", L"hover", 0.12));
            layout.Customize(L"SelShapeGrp", L"&#xE71A;", L"selSecShape");
            x += Card(L"&#xE8B3;", Str(L"selShape"), L"", Combo(L"SelShape", s.GetNamedString(L"shape", L"").c_str(), { { L"", Str(L"selShapeOne") }, { L"apart", Str(L"selShapeApart") } }));
            x += Card(L"&#xE71A;", Str(L"selRadius"), L"", px(L"SelRadius", L"radius", 8.0, 0, 20, 1));
            x += Card(L"&#xE739;", Str(L"outline"), L"",
                      Combo(L"SelOutline", ol, { { L"none", Str(L"outlineNone") }, { L"selected", Str(L"selOlSel") }, { L"always", Str(L"selOlAll") } }));
            {
                Need need(ol == L"none", NeedNot(L"outline", Str(L"outlineNone")));
                x += Card(L"&#xE7A8;", Str(L"outlineWidth"), L"", px(L"SelOutlineW", L"outlineW", 1.0, 0.5, 4, 0.5));
            }
            x += Card(L"&#xE768;", Str(L"selAnim"), Str(L"selAnimDesc"),
                      Combo(L"SelAnim", an, { { L"none", Str(L"tintNone") }, { L"fade", Str(L"selFade") }, { L"grow", Str(L"selGrow") } }));
            x += Card(L"&#xE8B7;", Str(L"selDrop"), Str(L"selDropDesc"), Toggle(L"SelDrop", s.GetNamedBoolean(L"drop", true)));
            // The rectangle: its own, with its own picture.
            layout.Customize(L"SelBandGrp", L"&#xE739;", L"selSecBand");
            x += WNote(Str(L"selBandNote"));
            std::wstring band = L"<Viewbox StretchDirection=\"DownOnly\"><Grid><StackPanel Orientation=\"Horizontal\" Spacing=\"44\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\">";
            for (int i = 0; i < 5; i++) band += SelIcon(i, 44, L"");
            band += L"</StackPanel><Border x:Name=\"SelBandDemo\" Width=\"248\" Height=\"76\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\"/></Grid></Viewbox>";
            x += PreviewBack(L"select", L"Height=\"128\" Margin=\"0,0,0,4\"", band);
            x += Card(L"&#xE790;", Str(L"selBandColor"), L"", SelColorBox(L"SelBandColor", s.GetNamedString(L"bandColor", L"accent").c_str(), true));
            x += Card(L"&#xE706;", Str(L"selBandStrength"), L"", pct(L"SelBandStrength", L"bandStrength", 0.30));
            x += Card(L"&#xE71A;", Str(L"selBandRadius"), L"", px(L"SelBandRadius", L"bandRadius", 2.0, 0, 20, 1));
            x += Card(L"&#xE739;", Str(L"selBandLine"), L"", Toggle(L"SelBandLine", s.GetNamedBoolean(L"bandLine", true)));
            return layout.Finish();
        }

        // Blend into wallpaper: its own page (it was on Icons, under the tint, and the Home tile
        // named after it opened Icons, round 11).
        std::wstring BlendSample();
        std::wstring PageBlend()
        {
            auto ic = g.data.GetNamedObject(L"icons", JsonObject());
            Appearance layout;
            auto& x = layout.rows;
            x = BlendSample() + Section(Str(L"lookStyle"));
            x += Card(L"&#xE81E;", Str(L"blend"), L"", Toggle(L"IconBlend", ic.GetNamedBoolean(L"blend", false)));
            // (All of it is for boxes that blend in on their own, too.)
            Need need(!ic.GetNamedBoolean(L"blendUsed", true), NeedOn(L"blend"));
            x += Card(L"&#xE706;", Str(L"blendStrength"), Str(L"blendStrengthDesc"),
                      Percent(L"IconBlendS", ic.GetNamedNumber(L"blendStrength", 0.8), Def(L"icons", L"blendStrength", 0.8), 10));
            layout.Customize(L"BlendScopeGrp", L"&#xE7F4;", L"lookIconScope");
            x += Card(L"&#xE7F4;", Str(L"iconsDesktop"), L"", Toggle(L"IconDesk", ic.GetNamedBoolean(L"desktop", false)));
            x += Card(L"&#xE8A9;", Str(L"blendBoxes"), Str(L"blendBoxesDesc"), Toggle(L"IconBlendBoxes", ic.GetNamedBoolean(L"blendBoxes", true)));
            layout.Customize(L"BlendRestoreGrp", L"&#xE7C9;", L"lookRestore");
            x += Card(L"&#xE7C9;", Str(L"fullHover"), L"", Toggle(L"IconFullHover", ic.GetNamedBoolean(L"fullHover", true)));
            x += Card(L"&#xE7F8;", Str(L"fullActive"), Str(L"fullActiveDesc"), Toggle(L"IconFullActive", ic.GetNamedBoolean(L"fullActive", false)));
            return layout.Finish() + Caption(Str(L"blendScopeNote"));
        }

        // About: what Deskboxes is, how it works and why it is quick (round 11).
        std::wstring PageAbout()
        {
            std::wstring x;
            auto part = [&](const wchar_t* glyph, const wchar_t* head, const wchar_t* body)
            {
                x += L"<Border Style=\"{StaticResource DbxPanelStyle}\">"
                     L"<Grid ColumnSpacing=\"16\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                     L"<FontIcon Glyph=\"" + std::wstring(glyph) + L"\" FontSize=\"20\" VerticalAlignment=\"Top\" Margin=\"0,2,0,0\" Foreground=\"{ThemeResource AccentTextFillColorPrimaryBrush}\"/>"
                     L"<StackPanel Grid.Column=\"1\" Spacing=\"4\"><TextBlock Text=\"" + Str(head) + L"\" Style=\"{StaticResource BodyStrongTextBlockStyle}\"/>"
                     L"<TextBlock Text=\"" + Str(body) + L"\" TextWrapping=\"Wrap\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/></StackPanel></Grid></Border>";
            };
            x += Section(Str(L"aboutHowHead"));
            part(L"&#xE8A9;", L"aboutFilesHead", L"aboutFiles");
            part(L"&#xE7F4;", L"aboutDrawHead", L"aboutDraw");
            part(L"&#xE8B7;", L"aboutShellHead", L"aboutShell");
            x += Section(Str(L"aboutFastHead"));
            part(L"&#xE945;", L"aboutRustHead", L"aboutRust");
            part(L"&#xE9D9;", L"aboutGpuHead", L"aboutGpu");
            part(L"&#xE916;", L"aboutLazyHead", L"aboutLazy");
            part(L"&#xE72E;", L"aboutSafeHead", L"aboutSafe");
            x += VersionLine();
            return x;
        }

        // Report a bug (round 20): the repository's bug form, opened with the version and Windows
        // filled in, and the logs folder (what to attach).
        std::wstring RegText(const wchar_t* value)
        {
            wchar_t buf[128]{};
            DWORD sz = sizeof(buf);
            if (RegGetValueW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", value, RRF_RT_REG_SZ, nullptr, buf, &sz) != ERROR_SUCCESS) return L"";
            return buf;
        }

        // As winver says it: "Windows 11 25H2 (OS Build 26200.7171)".
        // (Read once: the page is made on every refresh.)
        const std::wstring& WindowsText()
        {
            static const std::wstring text = [] {
            std::wstring build = RegText(L"CurrentBuild");
            DWORD ubr = 0, sz = sizeof(ubr);
            RegGetValueW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", L"UBR", RRF_RT_REG_DWORD, nullptr, &ubr, &sz);
            std::wstring x = _wtoi(build.c_str()) >= 22000 ? L"Windows 11" : L"Windows 10";
            std::wstring dv = RegText(L"DisplayVersion");
            if (!dv.empty()) x += L" " + dv;
            if (!build.empty()) x += L" (" + Str(L"osBuild") + L" " + build + (ubr ? L"." + std::to_wstring(ubr) : std::wstring()) + L")";
            return x;
            }();
            return text;
        }

        std::wstring UrlPart(const std::wstring& s)
        {
            int n = WideCharToMultiByte(CP_UTF8, 0, s.c_str(), (int)s.size(), nullptr, 0, nullptr, nullptr);
            std::string u(n, '\0');
            WideCharToMultiByte(CP_UTF8, 0, s.c_str(), (int)s.size(), u.data(), n, nullptr, nullptr);
            const wchar_t* hex = L"0123456789ABCDEF";
            std::wstring o;
            for (unsigned char c : u)
            {
                if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '.' || c == '_' || c == '~')
                    o += (wchar_t)c;
                else
                {
                    o += L'%';
                    o += hex[c >> 4];
                    o += hex[c & 15];
                }
            }
            return o;
        }

        std::wstring AppVersion()
        {
            return std::wstring(g.data.GetNamedObject(L"app", JsonObject()).GetNamedString(L"version", L"").c_str());
        }

        std::wstring BugUrl()
        {
            return L"https://github.com/deskboxes/deskboxes/issues/new?template=bug_report.yml&version=" + UrlPart(AppVersion()) + L"&windows=" + UrlPart(WindowsText());
        }

        std::wstring LogsDir()
        {
            wchar_t buf[MAX_PATH]{};
            if (!GetEnvironmentVariableW(L"LOCALAPPDATA", buf, MAX_PATH)) return L"";
            return std::wstring(buf) + L"\\Deskboxes\\logs";
        }

        std::wstring PageBug()
        {
            std::wstring x = Card(L"&#xE8A7;", Str(L"bugForm"), Str(L"bugFormDesc"), Btn(L"BugForm", Str(L"bugFormButton"), true, true));
            x += Card(L"&#xE8B7;", Str(L"bugLogs"), Str(L"bugLogsDesc"), Btn(L"BugLogs", Str(L"bugLogsButton")));
            x += L"<TextBlock Text=\"Deskboxes " + Esc(AppVersion()) + L" · " + Esc(WindowsText()) + L"\" Style=\"{StaticResource DbxCaptionTextStyle}\" Margin=\"1,12,0,0\" IsTextSelectionEnabled=\"True\"/>";
            return x;
        }

        std::wstring PageAz()
        {
            auto az = g.data.GetNamedObject(L"az", JsonObject());
            std::wstring x = Card(L"&#xE8C4;", Str(L"azBar"), Str(L"azBarDesc"), Toggle(L"AzBar", az.GetNamedBoolean(L"letterBar", true)));
            x += LookLink(L"GoEffects", L"pageTouches", L"azTags");
            return x;
        }

        std::wstring PageHide()
        {
            auto h = g.data.GetNamedObject(L"hide", JsonObject());
            std::wstring x = Card(L"&#xE91B;", Str(L"hideDbl"), L"", Toggle(L"HideDbl", h.GetNamedBoolean(L"doubleClick", false)));
            x += Section(Str(L"hideTargets"));
            x += Card(L"&#xE80A;", Str(L"hideIcons"), L"", Toggle(L"HideIcons", h.GetNamedBoolean(L"icons", true)));
            x += Card(L"&#xE8B7;", Str(L"hideBoxes"), L"", Toggle(L"HideBoxes", h.GetNamedBoolean(L"boxes", true)));
            x += Card(L"&#xECA5;", Str(L"hideWidgets"), L"", Toggle(L"HideWidgets", h.GetNamedBoolean(L"widgets", true)));
            x += Card(L"&#xE8A0;", Str(L"hideSidebar"), L"", Toggle(L"HideSidebar", h.GetNamedBoolean(L"sidebar", true)));
            x += Card(L"&#xE721;", Str(L"hideSearch"), L"", Toggle(L"HideSearch", h.GetNamedBoolean(L"search", true)));
            return x;
        }

        std::wstring PagePeek()
        {
            return Card(L"&#xE8FF;", Str(L"peek"), L"", Toggle(L"ExPeek", g.data.GetNamedObject(L"extras", JsonObject()).GetNamedBoolean(L"peek", true)));
        }

        std::wstring PageFolder()
        {
            auto fb = g.data.GetNamedObject(L"folderBoxes", JsonObject());
            std::wstring x = Card(L"&#xED25;", Str(L"fbChoose"), L"", Btn(L"FbChoose", Str(L"fbChooseBtn"), true, true));
            x += Section(Str(L"fbKnown"));
            int i = 0;
            for (auto const& e : fb.GetNamedArray(L"known", JsonArray()))
            {
                auto o = e.GetObject();
                x += Card(L"&#xE8B7;", Esc(std::wstring(o.GetNamedString(L"name").c_str())), Esc(std::wstring(o.GetNamedString(L"path").c_str())),
                          Btn(L"FbNew" + std::to_wstring(i++), Str(L"fbMake")));
            }
            x += Section(Str(L"fbList"));
            auto list = fb.GetNamedArray(L"list", JsonArray());
            if (list.Size() == 0) x += Note(Str(L"fbNone"));
            for (auto const& e : list)
            {
                auto o = e.GetObject();
                x += Card(L"&#xE8A9;", Esc(std::wstring(o.GetNamedString(L"title").c_str())), Esc(std::wstring(o.GetNamedString(L"path").c_str())),
                          Btn(L"FbChange" + std::to_wstring((long long)o.GetNamedNumber(L"id")), Str(L"fbChange")));
            }
            return x;
        }

        std::wstring PageAbove()
        {
            auto a = g.data.GetNamedObject(L"above", JsonObject());
            std::wstring hk = a.GetNamedString(L"hotkey", L"win+shift+d").c_str(), corner = a.GetNamedString(L"corner", L"").c_str();
            std::wstring keys = Combo(L"AboveKey", hk, { { L"", Str(L"aboveNone") }, { L"win+shift+d", L"Win + Shift + D" }, { L"ctrl+alt+d", L"Ctrl + Alt + D" },
                                                         { L"ctrl+shift+space", L"Ctrl + Shift + " + Str(L"keySpace") }, { L"ctrl+alt+b", L"Ctrl + Alt + B" } });
            std::wstring x = Card(L"&#xE765;", Str(L"aboveKey"), Str(L"aboveKeyDesc"), keys);
            if (!hk.empty() && !a.GetNamedBoolean(L"hotkeyOk", true))
                x += L"<InfoBar IsOpen=\"True\" IsClosable=\"False\" Severity=\"Warning\" Message=\"" + Str(L"aboveKeyTaken") + L"\"/>";
            std::wstring corners = Combo(L"AboveCorner", corner, { { L"", Str(L"aboveNone") }, { L"tl", Str(L"cornerTL") }, { L"tr", Str(L"cornerTR") }, { L"bl", Str(L"cornerBL") }, { L"br", Str(L"cornerBR") } });
            x += Card(L"&#xE7C4;", Str(L"aboveCorner"), Str(L"aboveCornerDesc"), corners);
            x += LookLink(L"GoEffects", L"pageTouches", L"aboveDim");
            const bool side = g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedObject(L"sidebar", JsonObject()).GetNamedBoolean(L"on", false);
            if (Need need(!side, NeedOn(L"wSideOn", L"pageSidebar")); true)
                x += Card(L"&#xE8A0;", Str(L"aboveSide"), L"", Toggle(L"AboveSide", a.GetNamedBoolean(L"sidebar", true)));
            x += Card(L"&#xE768;", Str(L"aboveTry"), Str(L"aboveTryDesc"), Btn(L"AboveNow", Str(L"aboveTry"), true, true));
            return x;
        }

        // Desktop pages: on or off, the pages themselves, how to go from page to page, the slide.
        std::wstring PagePages()
        {
            auto p = g.data.GetNamedObject(L"pages", JsonObject());
            auto on = [&](const wchar_t* k) { return p.GetNamedBoolean(k, true); };
            std::wstring x = Card(L"&#xE7C4;", Str(L"pagesOn"), Str(L"pagesOnDesc"), Toggle(L"PgOn", on(L"enabled")));
            // The pages, in order: show, rename, move, delete; and a new one.
            x += Section(Str(L"pagesList"));
            auto list = p.GetNamedArray(L"list", JsonArray());
            double cur = p.GetNamedNumber(L"current", 0);
            uint32_t n = list.Size();
            for (uint32_t i = 0; i < n; ++i)
            {
                auto o = list.GetObjectAt(i);
                double id = o.GetNamedNumber(L"id");
                std::wstring s = std::to_wstring((long long)id);
                std::wstring desc = Fill(Fill(Str(L"pagesCount"), L"{b}", std::to_wstring((long long)o.GetNamedNumber(L"boxes"))), L"{i}", std::to_wstring((long long)o.GetNamedNumber(L"icons")));
                if (id == cur) desc = Str(L"pagesCurrent") + L"  \x00B7  " + desc;
                std::wstring ctl = L"<StackPanel Orientation=\"Horizontal\" Spacing=\"4\" HorizontalAlignment=\"Right\">";
                ctl += id == cur ? std::wstring() : Btn(L"PgGo" + s, Str(L"pagesGo"));
                ctl += IconButton(L"PgRen" + s, L"&#xE8AC;", Str(L"pagesRename"), true);
                ctl += IconButton(L"PgUp" + s, L"&#xE70E;", Str(L"pagesUp"), i > 0);
                ctl += IconButton(L"PgDown" + s, L"&#xE70D;", Str(L"pagesDown"), i + 1 < n);
                ctl += IconButton(L"PgDel" + s, L"&#xE74D;", Str(L"pagesDelete"), n > 1);
                ctl += L"</StackPanel>";
                x += Card(id == cur ? L"&#xE7C4;" : L"&#xE737;", std::to_wstring(i + 1) + L".  " + Esc(std::wstring(o.GetNamedString(L"name", L"").c_str())), desc, ctl);
            }
            x += AddButton(L"PgNew", Str(L"pagesNew"));
            std::wstring nf = p.GetNamedString(L"newFiles", L"current").c_str();
            Need need(!on(L"enabled"), NeedOn(L"pagesOn"));
            x += Card(L"&#xE8E5;", Str(L"pagesNewFiles"), Str(L"pagesNewFilesDesc"),
                      Combo(L"PgNewFiles", nf == L"first" ? L"first" : L"current", { { L"current", Str(L"pagesNewCurrent") }, { L"first", Str(L"pagesNewFirst") } }));
            // Going from page to page.
            x += Section(Str(L"pagesSwitch"));
            x += Card(L"&#xE765;", Str(L"pagesAltKeys"), L"", Toggle(L"PgAlt", on(L"altKeys")));
            x += Card(L"&#xE7C9;", Str(L"pagesSwipe"), Str(L"pagesSwipeDesc"), Toggle(L"PgSwipe", on(L"swipe")));
            x += Card(L"&#xE962;", Str(L"pagesMiddle"), L"", Toggle(L"PgMiddle", on(L"middleDrag")));
            x += Card(L"&#xE962;", Str(L"pagesBoth"), L"", Toggle(L"PgBoth", on(L"bothDrag")));
            x += Card(L"&#xE8A0;", Str(L"pagesEdgePull"), L"", Toggle(L"PgEdgePull", on(L"edgePull")));
            x += Card(L"&#xE8AB;", Str(L"pagesEdgeDrag"), Str(L"pagesEdgeDragDesc"), Toggle(L"PgEdgeDrag", on(L"edgeDrag")));
            x += LookLink(L"GoEffects", L"pageTouches", L"pagesLook");
            // Several screens (only once a second one was seen).
            if (p.GetNamedNumber(L"screens", 1) > 1)
            {
                x += Section(Str(L"pagesScreens"));
                x += Note(Str(L"pagesScreensNote"));
                x += Card(L"&#xE7F4;", Str(L"pagesScreenNotice"), Str(L"pagesScreenNoticeDesc"), Toggle(L"PgScreenNotice", on(L"screenNotice")));
            }
            return x;
        }

        std::wstring PageSaved()
        {
            auto sv = g.data.GetNamedObject(L"saved", JsonObject());
            std::wstring x = Card(L"&#xE74E;", Str(L"saveNow"), Str(L"saveNowDesc"), Btn(L"SaveNow", Str(L"saveNowButton"), true, true));
            auto list = [&](const wchar_t* key, const wchar_t* title, bool del)
            {
                x += Section(Str(title));
                auto a = sv.GetNamedArray(key, JsonArray());
                if (a.Size() == 0) x += Note(Str(L"noSaved"));
                for (auto const& e : a)
                {
                    auto o = e.GetObject();
                    std::wstring id = std::to_wstring((long long)o.GetNamedNumber(L"id"));
                    // A small picture of where its boxes are (as Home's map draws them).
                    std::wstring pic = L"<Border Width=\"96\" Height=\"54\" CornerRadius=\"4\" BorderThickness=\"1\" BorderBrush=\"{ThemeResource CardStrokeColorDefaultBrush}\" Background=\"{ThemeResource SubtleFillColorSecondaryBrush}\" AutomationProperties.AccessibilityView=\"Raw\" Margin=\"0,0,8,0\"><Canvas>";
                    for (auto const& rv : o.GetNamedArray(L"rects", JsonArray()))
                    {
                        auto r = rv.GetArray();
                        if (r.Size() < 4) continue;
                        double rx = r.GetNumberAt(0) * 94, ry = r.GetNumberAt(1) * 52, rw = std::max(2.0, r.GetNumberAt(2) * 94), rh = std::max(2.0, r.GetNumberAt(3) * 52);
                        pic += L"<Rectangle Canvas.Left=\"" + Num(rx) + L"\" Canvas.Top=\"" + Num(ry) + L"\" Width=\"" + Num(rw) + L"\" Height=\"" + Num(rh) + L"\" RadiusX=\"1.5\" RadiusY=\"1.5\" Fill=\"{ThemeResource AccentFillColorDefaultBrush}\" Opacity=\"0.7\"/>";
                    }
                    pic += L"</Canvas></Border>";
                    std::wstring ctl = L"<StackPanel Orientation=\"Horizontal\" Spacing=\"4\" VerticalAlignment=\"Center\">" + pic + Btn(L"Restore" + id, Str(L"restoreButton"));
                    if (del) ctl += IconButton(L"RenSaved" + id, L"&#xE8AC;", Str(L"renameSaved"), true) + IconButton(L"DelSaved" + id, L"&#xE74D;", Str(L"deleteSaved"), true);
                    ctl += L"</StackPanel>";
                    std::wstring when = Esc(std::wstring(o.GetNamedString(L"when").c_str())), name = Esc(std::wstring(o.GetNamedString(L"name", L"").c_str()));
                    std::wstring boxes = Str(L"boxesN") + std::to_wstring((long long)o.GetNamedNumber(L"boxes"));
                    x += Card(L"&#xE81C;", name.empty() ? when : name, name.empty() ? boxes : when + L" \u00B7 " + boxes, ctl);
                }
            };
            list(L"list", L"savedList", true);
            list(L"backups", L"backupsList", false);
            // Everything to one file, and back (another PC).
            x += Section(Str(L"transfer"));
            x += Card(L"&#xEDE1;", Str(L"exportAll"), Str(L"exportAllDesc"), Btn(L"ExportAll", Str(L"exportButton")));
            x += Card(L"&#xE70B;", Str(L"exportPersonal"), L"", Toggle(L"ExportPersonal", sv.GetNamedBoolean(L"exportPersonal", true)));
            x += Card(L"&#xE8B5;", Str(L"importAll"), Str(L"importAllDesc"), Btn(L"ImportAll", Str(L"importButton")));
            return x;
        }

        std::wstring SearchAppearance();
        std::wstring PageSearch()
        {
            auto se = g.data.GetNamedObject(L"search", JsonObject());
            std::wstring x;
            x += Card(L"&#xE721;", Str(L"searchField"), Str(L"searchFieldDesc"), Toggle(L"SearchField", se.GetNamedBoolean(L"field", true)));
            x += Card(L"&#xE765;", Str(L"typeSearch"), L"", Toggle(L"TypeSearch", se.GetNamedBoolean(L"typeToSearch", true)));
            x += Card(L"&#xE8FD;", Str(L"searchResults"), Str(L"searchResultsDesc"), Toggle(L"SearchResults", se.GetNamedBoolean(L"results", true)));
            {
                Need need(!se.GetNamedBoolean(L"results", true), NeedOn(L"searchResults"));
                x += Card(L"&#xED1A;", Str(L"searchHideToggle"), Str(L"searchHideToggleDesc"), Toggle(L"SearchHideToggle", se.GetNamedBoolean(L"hideToggle", true)));
            }
            x += Section(Str(L"searchPlace"));
            std::wstring pos = se.GetNamedString(L"position", L"bottom").c_str();
            x += Card(L"&#xE8A0;", Str(L"searchPosition"), Str(L"searchPositionDesc"),
                      Combo(L"SearchPosition", pos == L"top" ? L"top" : L"bottom", { { L"bottom", Str(L"searchBottom") }, { L"top", Str(L"searchTop") } }));
            if (se.GetNamedBoolean(L"moved", false))
                x += Card(L"&#xE777;", Str(L"searchReset"), L"", Btn(L"SearchReset", Str(L"searchResetBtn")));
            return x + L"<StackPanel x:Name=\"SearchAppearanceHead\">" + Section(Str(L"pageLook")) + L"</StackPanel>" + SearchAppearance();
        }

        std::wstring SearchAppearance()
        {
            auto se = g.data.GetNamedObject(L"search", JsonObject());
            auto lk = se.GetNamedObject(L"look", JsonObject());
            Appearance layout;
            auto& x = layout.rows;
            std::wstring sample = L"<Viewbox StretchDirection=\"DownOnly\" Margin=\"12\"><Grid>" + Frost(L"SearchFrost", L"8") + LR"(<Border x:Name="SearchSample">
                <Grid><Border x:Name="SearchSampleFill"/><Border x:Name="SearchSampleLine" VerticalAlignment="Stretch"/><Grid x:Name="SearchSampleRow" ColumnSpacing="8"><Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
                <FontIcon x:Name="SearchSampleIcon" Grid.Column="2" Glyph="&#xE721;" FontSize="12"/>
                <TextBlock x:Name="SearchSampleText" VerticalAlignment="Center" TextTrimming="CharacterEllipsis" Text=")" + Str(L"scSearch") +
                LR"("/><TextBlock x:Name="SearchSampleHint" Grid.Column="1" VerticalAlignment="Center" FontSize="12" Text="Ctrl+F"/></Grid></Grid></Border></Grid></Viewbox>)";
            x = PreviewBack(L"search", L"MinHeight=\"168\" AutomationProperties.AccessibilityView=\"Raw\"", sample);
            x += Card(L"&#xE721;", Str(L"lookStyle"), L"", Combo(L"SearchStyle", lk.GetNamedString(L"style", L"").c_str(), { { L"", L"Windows" }, { L"classic", Str(L"searchClassic") }, { L"glass", Str(L"style_glass") } }));
            std::wstring id = lk.GetNamedString(L"scheme", L"").c_str();
            {
                std::wstring items = Opt(L"", Str(L"mpal_windows"), id.empty()) + Opt(L"window", Str(L"wSideSchemeWindow"), id == L"window") + Opt(L"menus", Str(L"winPaletteMenus"), id == L"menus");
                items += PaletteItems(id);
                x += Card(L"&#xE790;", Str(L"colorPalette"), L"", ComboOf(L"SearchScheme", items));
            }
            if (!lk.GetNamedBoolean(L"schemeOk", true)) x += Note(Str(id == L"menus" ? L"wSideSchemeNoMenus" : L"wSideSchemeNone"));
            auto accents = lk.GetNamedArray(L"accents", JsonArray());
            x += AccentCard(L"SearchSchemeAccent", L"", accents, lk.GetNamedString(L"schemeAccent", L"").c_str(), !lk.GetNamedString(L"scheme", L"").empty());
            layout.Customize(L"SearchSizeGrp", L"&#xE740;", L"lookSize");
            std::wstring size = lk.GetNamedString(L"size", L"m").c_str();
            x += Card(L"&#xE740;", Str(L"searchSize"), L"",
                      Combo(L"SearchSize", size, { { L"s", Str(L"searchSmall") }, { L"m", Str(L"searchMedium") }, { L"l", Str(L"searchLarge") } }));
            bool collapsed = se.GetNamedBoolean(L"collapsed", false);
            x += Card(L"&#xE71E;", Str(L"searchIcon"), Str(L"searchIconDesc"), Toggle(L"SearchCollapsed", collapsed));
            {
                Need need(collapsed, NeedOff(L"searchIcon"));
                double def = se.GetNamedNumber(L"widthDef", 220), mx = (std::max)(def, std::floor(se.GetNamedNumber(L"widthMax", 800) / 10.0) * 10.0);
                x += Card(L"&#xE7A8;", Str(L"searchWidth"), Str(L"searchWidthDesc"), NumSlider(L"SearchWidth", se.GetNamedNumber(L"width", def), 120, mx, 10, L"px", def));
            }
            x += Card(L"&#xE765;", Str(L"searchHint"), Str(L"searchHintDesc"), Toggle(L"SearchHint", lk.GetNamedBoolean(L"hint", false)));
            layout.Customize(L"SearchSurfaceGrp", L"&#xE81E;", L"menuSecSurface");
            double opDef = lk.GetNamedNumber(L"opacityDef", 0.9);
            const bool glass = lk.GetNamedString(L"material", L"") == L"custom";
            x += MaterialCard(L"SearchMaterial", lk.GetNamedString(L"material", L"").c_str());
            x += ClearCard(L"SearchClear", lk);
            if (glass) x += Card(L"&#xE81E;", Str(L"transparency"), L"", Percent(L"SearchOpacity", 1.0 - lk.GetNamedNumber(L"opacity", opDef), 1.0 - opDef, 0, 70));
            x += Card(L"&#xE7B3;", Str(L"searchRest"), L"", Percent(L"SearchRest", lk.GetNamedNumber(L"rest", 1), 1, 20, 100));
            if (glass)
            {
                Need clear(lk.GetNamedNumber(L"opacity", opDef) >= 1, NeedAbove(L"transparency"));
                x += Card(L"&#xE8B9;", Str(L"blur"), L"", Toggle(L"SearchBlur", lk.GetNamedBoolean(L"blur", true)));
            }
            layout.Customize(L"SearchShapeGrp", L"&#xE71A;", L"menuSecShape");
            x += Card(L"&#xE71A;", Str(L"searchRound"), L"", NumSlider(L"SearchRound", lk.GetNamedNumber(L"radius", 4), 0, 20, 1, L"px", lk.GetNamedNumber(L"radiusDef", 4)));
            x += Card(L"&#xE81E;", Str(L"wSideShadow"), L"", Toggle(L"SearchShadow", lk.GetNamedBoolean(L"shadow", true)));
            std::wstring ol = lk.GetNamedString(L"outline", L"").c_str();
            x += Card(L"&#xE739;", Str(L"outline"), L"",
                      Combo(L"SearchOutline", ol, { { L"", Str(L"outlineFaint") }, { L"none", Str(L"outlineNone") }, { L"accent", Str(id.empty() ? L"outlineAccent" : L"winFromScheme") },
                                                    { L"white", Str(L"outlineWhite") }, { L"black", Str(L"outlineBlack") }, { L"custom", Str(L"selCustom") } }));
            {
                Need need(ol != L"custom", NeedPick(L"outline", Str(L"selCustom")));
                std::vector<Swatch> v;
                for (auto const& a : accents)
                {
                    auto pair = a.GetArray();
                    std::wstring rgb = pair.GetStringAt(1).c_str();
                    v.push_back({ rgb, Dot(rgb), PaletteColor(pair.GetStringAt(0).c_str()) });
                }
                if (v.empty()) AddBright(v);
                x += Card(L"&#xE790;", Str(L"wSideOutlineColor"), L"", ColorField(L"SearchOutlineColor", lk.GetNamedString(L"outlineColor", lk.GetNamedString(L"outlineRgb", L"")).c_str(), v));
            }
            {
                Need need(ol == L"none", NeedNot(L"outline", Str(L"outlineNone")));
                Need rim(ol.empty() && lk.GetNamedString(L"style", L"") == L"glass" && lk.GetNamedString(L"material", L"") == L"liquid", NeedNot(L"outline", Str(L"outlineFaint")));
                x += Card(L"&#xE7A8;", Str(L"outlineWidth"), L"", NumSlider(L"SearchOutlineW", lk.GetNamedNumber(L"outlineW", 1), 0.5, 4, 0.5, L"px", 1));
            }
            return layout.Finish();
        }

        std::wstring PageLocks()
        {
            auto app = g.data.GetNamedObject(L"app", JsonObject());
            return Card(L"&#xE72E;", Str(L"lockAll"), Str(L"lockAllShort"), Toggle(L"LockAll", app.GetNamedBoolean(L"lockAll", false)));
        }

        std::wstring PagePrivacy()
        {
            auto app = g.data.GetNamedObject(L"app", JsonObject());
            std::wstring x = Card(L"&#xED1A;", Str(L"privacyAllow"), L"", Toggle(L"Privacy", app.GetNamedBoolean(L"privacy", false))) +
                             Card(L"&#xE700;", Str(L"privacyMenu"), L"", Toggle(L"PrivacyMenu", app.GetNamedBoolean(L"privacyMenu", true))) +
                             LookLink(L"GoEffects", L"pageTouches", L"privacyFade");
            x += Section(Str(L"privacyHides"));
            x += Card(L"&#xE8B7;", Str(L"privacyNames"), Str(L"privacyNamesDesc"), Toggle(L"PrivacyNames", app.GetNamedBoolean(L"privacyNames", true)));
            x += Card(L"&#xE8A9;", Str(L"privacyTitles"), L"", Toggle(L"PrivacyTitles", app.GetNamedBoolean(L"privacyTitles", true)));
            x += Card(L"&#xE707;", Str(L"privacyPlace"), L"", Toggle(L"PrivacyPlace", app.GetNamedBoolean(L"privacyPlace", true)));
            auto hidden = app.GetNamedArray(L"privacyWidgets", JsonArray());
            auto hides = [&](const wchar_t* kind)
            {
                for (auto const& v : hidden)
                    if (v.ValueType() == JsonValueType::String && v.GetString() == kind) return true;
                return false;
            };
            std::wstring rows;
            for (auto const& p : kPrivateKinds)
            {
                auto const& k = WKindOf(p.kind);
                rows += Card(k.glyph, Str(k.name), L"", Toggle(p.control, hides(p.kind)));
            }
            x += Group(L"PrivacyWidgetsGroup", L"&#xE74C;", Str(L"privacyWidgets"), false, rows, Str(L"privacyWidgetsDesc"), L"PrivacyWidgetsSub", false);
            return x;
        }

        std::wstring ExeDir()
        {
            static const std::wstring dir = []
            {
                wchar_t p[MAX_PATH]{};
                GetModuleFileNameW(nullptr, p, MAX_PATH);
                std::wstring s = p;
                return s.substr(0, s.find_last_of(L'\\'));
            }();
            return dir;
        }

        // The file of a picture or clip in the theme and language shown, without its extension:
        // NAME, NAME_l in the light theme, and either with _pl after it in Polish. Pictures with
        // nothing to read in them are there once, for every language. (Each looked for once.)
        std::wstring ArtFile(const std::wstring& name, bool light)
        {
            std::wstring file = name + (light ? L"_l" : L"");
            if (Str(L"artLang") != L"pl") return file;
            static std::map<std::wstring, bool> known;
            auto [it, added] = known.try_emplace(file, false);
            if (added) it->second = GetFileAttributesW((ExeDir() + L"\\settings\\" + file + L"_pl.jpg").c_str()) != INVALID_FILE_ATTRIBUTES;
            return it->second ? file + L"_pl" : file;
        }

        // The clip of a feature (settings/CLIP.mp4, CLIP_l.mp4 in the light theme), if there is one.
        // (Looked for once each: a page's markup is made again on every refresh.)
        bool HasClip(const wchar_t* clip)
        {
            if (!clip) return false;
            static std::map<std::wstring, bool> known;
            auto [it, added] = known.try_emplace(clip, false);
            if (added) it->second = GetFileAttributesW((ExeDir() + L"\\settings\\" + clip + L".mp4").c_str()) != INVALID_FILE_ATTRIBUTES;
            return it->second;
        }

        // Use the smallest bitmap large enough for the window's current scale.
        std::wstring SettingsIconSource(const std::wstring& tag, double size)
        {
            const auto& name = tag;
            const auto path = ExeDir() + L"\\settings\\icons\\" + name;
            const auto uri = L"ms-appx:///settings/icons/" + name;
            const auto dpi = GetDpiForWindow(g.hwnd);
            const auto pixels = size * (dpi ? dpi : 96) / 96.0;
            auto exists = [&](const std::wstring& suffix)
            {
                return GetFileAttributesW((path + suffix).c_str()) != INVALID_FILE_ATTRIBUTES;
            };
            for (int candidate : {16, 20, 24, 32, 48})
            {
                if (candidate < pixels) continue;
                auto suffix = L"-" + std::to_wstring(candidate) + L".png";
                if (exists(suffix))
                    return L"<BitmapImage UriSource=\"" + uri + suffix + L"\"/>";
            }
            if (exists(L".png"))
                return L"<BitmapImage UriSource=\"" + uri + L".png\"/>";
            auto px = Num(std::ceil(size * 3));
            return L"<SvgImageSource UriSource=\"" + uri + L".svg\" RasterizePixelWidth=\"" + px +
                   L"\" RasterizePixelHeight=\"" + px + L"\"/>";
        }

        std::wstring SettingsIcon(const std::wstring& name, double size, const wchar_t* valign = L"Center")
        {
            auto s = Num(size);
            return L"<Image Width=\"" + s + L"\" Height=\"" + s + L"\" VerticalAlignment=\"" + valign +
                   L"\" HorizontalAlignment=\"Center\"><Image.Source>" + SettingsIconSource(name, size) + L"</Image.Source></Image>";
        }

        // A feature's picture, filling a rounded frame: res/settings/NAME.jpg in the dark theme,
        // NAME_l.jpg in the light one, NAME_pl.jpg in Polish (drawn scenes, made by tools/art). `corner`: the CornerRadius.
        // `clip` (with `key`, naming the elements Clip_KEY and ClipG_KEY): the feature's clip, which
        // WireClip plays over the picture while the pointer is on it; its first frame is the picture.
        std::wstring Pic(const std::wstring& name, const std::wstring& size, const wchar_t* corner, const wchar_t* clip, const std::wstring& key)
        {
            bool anim = HasClip(clip);
            // With a clip, the picture is its first frame and is loaded at its own size (448 wide
            // on a tile, 1280 on a page), as the clip's frames are, so both are scaled the same
            // way (see ClipState); without, Windows loads it at the size it shows at.
            std::wstring decode = !anim ? L"" : name.rfind(L"t_", 0) == 0 || name.rfind(L"w_", 0) == 0 ? L" DecodePixelWidth=\"448\"" : L" DecodePixelWidth=\"1280\"";
            auto img = [&](const wchar_t* theme, const std::wstring& file)
            { return std::wstring(L"<ResourceDictionary x:Key=\"") + theme + L"\"><BitmapImage x:Key=\"Pic\" UriSource=\"ms-appx:///settings/" + file + L".jpg\"" + decode + L"/></ResourceDictionary>"; };
            // The picture; with a clip, it lies over the video (named Still_KEY) covering exactly
            // what the video does (inside the outline, which is drawn apart over both), so nothing
            // moves when one gives way to the other.
            std::wstring x = L"<Border " + (anim ? L"x:Name=\"Still_" + key + L"\" IsHitTestVisible=\"False\" Margin=\"1\"" : size) + L" CornerRadius=\"" + corner + L"\"" +
                   (anim ? L"" : L" BorderBrush=\"{ThemeResource CardStrokeColorDefaultBrush}\" BorderThickness=\"1\"") + L">"
                   L"<Border.Resources><ResourceDictionary><ResourceDictionary.ThemeDictionaries>" + img(L"Default", ArtFile(name, false)) + img(L"Dark", ArtFile(name, false)) + img(L"Light", ArtFile(name, true)) +
                   L"</ResourceDictionary.ThemeDictionaries></ResourceDictionary></Border.Resources>";
            // Let the Home image decode at its arranged size. A Viewbox scales
            // the already rasterized heading and icon labels a second time.
            if (name == L"home")
                return x + L"<Image Source=\"{ThemeResource Pic}\" Stretch=\"Uniform\" AutomationProperties.AccessibilityView=\"Raw\"/></Border>";
            x += L"<Border.Background><ImageBrush ImageSource=\"{ThemeResource Pic}\" Stretch=\"Uniform\" AlignmentY=\"Center\"/></Border.Background></Border>";
            if (!anim) return x;
            // The clip's frames (Clip_KEY, its name in the tag) in a brush like the picture's,
            // under it: transparent until a frame of it shows (see WireClip).
            return L"<Grid x:Name=\"ClipG_" + key + L"\" " + size + L">" +
                   L"<Border Margin=\"1\" CornerRadius=\"" + corner + L"\" Background=\"{ThemeResource CardBackgroundFillColorSecondaryBrush}\"/>"
                   L"<Border x:Name=\"Clip_" + key + L"\" Tag=\"" + clip + L"\" Margin=\"1\" CornerRadius=\"" + corner + L"\" IsHitTestVisible=\"False\" Opacity=\"0\">"
                   L"<Border.Background><ImageBrush Stretch=\"Uniform\" AlignmentY=\"Center\"/></Border.Background></Border>" + x +
                   L"<Border IsHitTestVisible=\"False\" CornerRadius=\"" + corner + L"\" BorderBrush=\"{ThemeResource CardStrokeColorDefaultBrush}\" BorderThickness=\"1\"/></Grid>";
        }

        // Match the desktop at the default strength. Interpolate between rendered
        // samples, keeping the wallpaper and icon positions fixed throughout.
        std::wstring BlendSample()
        {
            std::wstring x = LR"(<Viewbox StretchDirection="DownOnly" HorizontalAlignment="Left" AutomationProperties.AccessibilityView="Raw"><Grid Width="1000" Height="562.5">)";
            x += Pic(L"blend", L"");
            for (auto prefix : { L"blended", L"icons_only" })
                for (auto suffix : { L"40", L"", L"100" })
                {
                    std::wstring key = std::wstring(prefix) + suffix;
                    x += Pic(key, L"x:Name=\"Sample_" + key + L"\" Opacity=\"0\"");
                }
            return x + L"</Grid></Viewbox>";
        }

        // A key as a keycap.
        std::wstring Key(const std::wstring& k)
        {
            return L"<Border Background=\"{ThemeResource ControlFillColorDefaultBrush}\" BorderBrush=\"{ThemeResource ControlStrokeColorDefaultBrush}\" BorderThickness=\"1,1,1,2\" CornerRadius=\"4\" Padding=\"8,2\" MinWidth=\"28\">"
                   L"<TextBlock Text=\"" + k + L"\" FontSize=\"12\" HorizontalAlignment=\"Center\"/></Border>";
        }

        // Home: what Deskboxes is (a picture of it), quick actions, every feature as a tile with
        // its picture (click: its page; a switch where the feature has one) and the shortcuts.
        struct Tile { const wchar_t* page; const wchar_t* pic; const wchar_t* title; const wchar_t* desc; const wchar_t* scope; const wchar_t* key; };
        const Tile kTiles[] = {
            { L"tabs", L"tabs", L"pageTabs", L"tileTabs", nullptr, nullptr },
            { L"rollup", L"rollup", L"pageRollup", L"tileRollup", nullptr, nullptr },
            { L"rules", L"rules", L"pageRules", L"tileRules", nullptr, nullptr },
            { L"az", L"az", L"pageAz", L"tileAz", nullptr, nullptr },
            { L"blend", L"blend", L"pageBlend", L"tileBlend", L"icons", L"blend" },
            { L"folder", L"folder", L"pageFolder", L"tileFolder", nullptr, nullptr },
            { L"above", L"above", L"pageAbove", L"tileAbove", nullptr, nullptr },
            { L"hide", L"hide", L"pageHide", L"tileHide", L"hide", L"doubleClick" },
            { L"peek", L"peek", L"peek", L"tilePeek", L"extras", L"peek" },
            { L"saved", L"saved", L"pageSaved", L"tileSaved", nullptr, nullptr },
            { L"pages", L"pages", L"pagePages", L"tilePages", L"pages", L"enabled" },
            { L"search", L"search", L"pageSearch", L"tileSearch", L"search", L"field" },
            { L"locks", L"locks", L"pageLocks", L"tileLocks", L"app", L"lockAll" },
            { L"widgets", L"widgets", L"pageWidgets", L"tileWidgets", nullptr, nullptr },
            { L"privacy", L"privacy", L"pagePrivacy", L"tilePrivacy", L"app", L"privacy" },
        };

        bool TileOn(const Tile& t)
        {
            if (!t.scope) return false;
            std::wstring sc = t.scope, k = t.key;
            if (sc == L"app") return g.data.GetNamedObject(L"app", JsonObject()).GetNamedBoolean(k == L"lockAll" ? L"lockAll" : L"privacy", false);
            bool def = sc == L"search" || sc == L"pages" || sc == L"extras";
            return g.data.GetNamedObject(t.scope, JsonObject()).GetNamedBoolean(t.key, def);
        }

        // A count on Home (a number over its name); with `target`, a button to that page.
        std::wstring Stat(const wchar_t* key, size_t n, const wchar_t* label, const wchar_t* target, int row, int col)
        {
            std::wstring pos = L" Grid.Row=\"" + std::to_wstring(row) + L"\" Grid.Column=\"" + std::to_wstring(col) + L"\"";
            std::wstring body = L"<StackPanel VerticalAlignment=\"Center\"><TextBlock x:Name=\"StatN_" + std::wstring(key) + L"\" Text=\"" + std::to_wstring(n) +
                                L"\" Style=\"{StaticResource SubtitleTextBlockStyle}\"/><TextBlock Text=\"" + Str(label) +
                                L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" TextTrimming=\"CharacterEllipsis\"/></StackPanel>";
            if (!target)
                return L"<Border" + pos + L" Style=\"{StaticResource DbxTilePanelStyle}\" Padding=\"16,8\">" + body + L"</Border>";
            return L"<Button x:Name=\"Stat_" + std::wstring(target) + L"\"" + pos + L" AutomationProperties.Name=\"" + Str(label) +
                   L"\" Style=\"{StaticResource DbxTileButtonStyle}\" VerticalContentAlignment=\"Center\" Padding=\"16,8\">"
                   L"<Grid><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>" + body +
                   L"<FontIcon Grid.Column=\"1\" Glyph=\"&#xE76C;\" FontSize=\"12\" VerticalAlignment=\"Center\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/></Grid></Button>";
        }

        // "#RRGGBB" as its parts; false: not a color.
        bool Rgb(const std::wstring& hex, int& r, int& gr, int& b)
        {
            if (hex.size() != 7 || hex[0] != L'#') return false;
            unsigned v = 0;
            if (swscanf_s(hex.c_str() + 1, L"%x", &v) != 1) return false;
            r = (v >> 16) & 255; gr = (v >> 8) & 255; b = v & 255;
            return true;
        }

        // DeskMap's markup as Home's page was last made with it (PutMap puts it in).
        PerWindow<std::wstring> g_mapNext_;
#define g_mapNext g_mapNext_()

        // Home's map of the desktop page: the wallpaper (set by WireMap) and the boxes where
        // they are, in their colors, each a button to its group on the Boxes page. Drawn at the
        // screen's own size (DIPs, as the boxes' rects are) and scaled down to the card.
        std::wstring DeskMap()
        {
            auto desk = g.data.GetNamedObject(L"desk", JsonObject());
            double W = desk.GetNamedNumber(L"w", 0), H = desk.GetNamedNumber(L"h", 0);
            if (W < 100 || H < 100) return L"";
            auto num = [](double v) { return std::to_wstring((long long)std::lround(v)); };
            // What reads at the map's size (~420 wide): ~11 px text, hairline outlines.
            double font = W / 40, line = std::max(1.0, W / 700), corner = W / 150;
            std::wstring wall = desk.GetNamedString(L"color", L"#000000").c_str();
            std::wstring x = L"<Border Background=\"" + Esc(wall) + L"\" CornerRadius=\"6\" BorderBrush=\"{ThemeResource CardStrokeColorDefaultBrush}\" BorderThickness=\"1\">"
                             L"<Viewbox Stretch=\"Uniform\"><Grid Width=\"" + num(W) + L"\" Height=\"" + num(H) + L"\">"
                             L"<Border x:Name=\"MapWall\" Tag=\"" + Esc(std::wstring(desk.GetNamedString(L"wallpaper", L"").c_str())) + L"|" +
                             num(desk.GetNamedNumber(L"pos", 4)) + L"\"/><Canvas>";
            auto boxes = g.data.GetNamedArray(L"boxes", JsonArray());
            for (auto const& v : boxes)
            {
                auto o = v.GetObject();
                auto rc = o.GetNamedArray(L"rect", JsonArray());
                if (rc.Size() != 4) continue;
                double bx = rc.GetNumberAt(0), by = rc.GetNumberAt(1), bw = rc.GetNumberAt(2), bh = rc.GetNumberAt(3);
                if (bw < 1 || bh < 1) continue;
                // The box's background as the desktop shows it (its open tab's color, the theme's).
                unsigned argb = 0xD0202020;
                swscanf_s(o.GetNamedString(L"fill", L"#D0202020").c_str(), L"#%x", &argb);
                int a = argb >> 24, r = (argb >> 16) & 255, gr = (argb >> 8) & 255, b = argb & 255;
                bool lightBox = o.GetNamedBoolean(L"light", false);
                wchar_t fill[16], over[16];
                swprintf_s(fill, L"#%02X%02X%02X%02X", a, r, gr, b);
                swprintf_s(over, L"#%02X%02X%02X%02X", std::min(255, a + 0x30), std::min(255, r + 24), std::min(255, gr + 24), std::min(255, b + 24));
                std::wstring text = lightBox ? L"#E6000000" : L"#F2FFFFFF";
                std::wstring title = Esc(std::wstring(o.GetNamedString(L"title", L"").c_str()));
                std::wstring id = num(o.GetNamedNumber(L"id"));
                x += L"<Button x:Name=\"MapBox_" + id + L"\" AutomationProperties.Name=\"" + title + L"\" Canvas.Left=\"" + num(bx) + L"\" Canvas.Top=\"" + num(by) +
                     L"\" Width=\"" + num(bw) + L"\" Height=\"" + num(bh) + L"\" Padding=\"" + num(font * 0.6) + L"\" CornerRadius=\"" + num(corner) +
                     L"\" BorderThickness=\"" + num(line) + L"\" HorizontalContentAlignment=\"Stretch\" VerticalContentAlignment=\"Top\" UseSystemFocusVisuals=\"True\">"
                     L"<Button.Resources>"
                     L"<SolidColorBrush x:Key=\"ButtonBackground\" Color=\"" + fill + L"\"/><SolidColorBrush x:Key=\"ButtonBackgroundPointerOver\" Color=\"" + over + L"\"/>"
                     L"<SolidColorBrush x:Key=\"ButtonBackgroundPressed\" Color=\"" + fill + L"\"/>"
                     L"<SolidColorBrush x:Key=\"ButtonBorderBrush\" Color=\"#40FFFFFF\"/><SolidColorBrush x:Key=\"ButtonBorderBrushPointerOver\" Color=\"#E6FFFFFF\"/>"
                     L"<SolidColorBrush x:Key=\"ButtonBorderBrushPressed\" Color=\"#99FFFFFF\"/>"
                     L"<SolidColorBrush x:Key=\"ButtonForeground\" Color=\"" + text + L"\"/><SolidColorBrush x:Key=\"ButtonForegroundPointerOver\" Color=\"" + text + L"\"/>"
                     L"<SolidColorBrush x:Key=\"ButtonForegroundPressed\" Color=\"" + text + L"\"/>"
                     L"</Button.Resources>";
                auto tabs = o.GetNamedArray(L"tabs", JsonArray());
                if (tabs.Size() < 2)
                    x += L"<TextBlock Text=\"" + title + L"\" FontSize=\"" + num(font) + L"\" FontWeight=\"SemiBold\" TextTrimming=\"CharacterEllipsis\"/></Button>";
                else
                {
                    // Its tabs across its title, the open one filled.
                    uint32_t active = (uint32_t)o.GetNamedNumber(L"active", 0);
                    x += L"<Grid ColumnSpacing=\"" + num(font * 0.2) + L"\" Margin=\"" + num(-font * 0.3) + L"\"><Grid.ColumnDefinitions>";
                    for (uint32_t i = 0; i < tabs.Size(); ++i) x += L"<ColumnDefinition Width=\"*\"/>";
                    x += L"</Grid.ColumnDefinitions>";
                    for (uint32_t i = 0; i < tabs.Size(); ++i)
                    {
                        auto tb = tabs.GetObjectAt(i);
                        int tr = lightBox ? 0 : 255, tg = tr, tbv = tr;
                        std::wstring tc = tb.GetNamedString(L"color", L"").c_str();
                        bool own = Rgb(tc, tr, tg, tbv);
                        wchar_t pill[16];
                        swprintf_s(pill, L"#%02X%02X%02X%02X", own ? (i == active ? 0xE6 : 0x59) : i == active ? 0x33 : 0x10, tr, tg, tbv);
                        bool onLight = own && i == active ? 0.2126 * tr + 0.7152 * tg + 0.0722 * tbv > 150 : lightBox;
                        x += L"<Border Grid.Column=\"" + num(i) + L"\" Background=\"" + pill + L"\" CornerRadius=\"" + num(corner * 0.6) + L"\" Padding=\"" + num(font * 0.3) + L"," + num(font * 0.15) +
                             L"\"><TextBlock Text=\"" + Esc(std::wstring(tb.GetNamedString(L"title", L"").c_str())) + L"\" FontSize=\"" + num(font * 0.78) + L"\" FontWeight=\"" + (i == active ? L"SemiBold" : L"Normal") +
                             L"\" Opacity=\"" + (i == active ? L"1" : L"0.75") + L"\" Foreground=\"" + (onLight ? L"#E6000000" : L"#F2FFFFFF") + L"\" HorizontalAlignment=\"Center\" TextTrimming=\"CharacterEllipsis\"/></Border>";
                    }
                    x += L"</Grid></Button>";
                }
            }
            x += L"</Canvas>";
            if (boxes.Size() == 0)
                x += L"<Border Background=\"#99000000\" CornerRadius=\"" + num(corner * 2) + L"\" Padding=\"" + num(font) + L"," + num(font * 0.5) +
                     L"\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\"><TextBlock Text=\"" + Str(L"homeMapEmpty") + L"\" FontSize=\"" + num(font * 1.3) + L"\" Foreground=\"White\"/></Border>";
            x += L"</Grid></Viewbox></Border>";
            return x;
        }

        std::wstring PageHome()
        {
            auto app = g.data.GetNamedObject(L"app", JsonObject());
            // The picture with the name over it.
            std::wstring x = L"<Grid Margin=\"0,0,0,8\">" + Pic(L"home", L"") +
                             L"<Border CornerRadius=\"8\"><Border.Background><LinearGradientBrush StartPoint=\"0,0.5\" EndPoint=\"1,0.5\">"
                             L"<GradientStop Color=\"#F51A1120\" Offset=\"0\"/><GradientStop Color=\"#D41A1120\" Offset=\"0.398\"/><GradientStop Color=\"#001A1120\" Offset=\"0.545\"/></LinearGradientBrush></Border.Background></Border>"
                             L"<Grid><Grid.ColumnDefinitions><ColumnDefinition/><ColumnDefinition/></Grid.ColumnDefinitions>"
                             L"<StackPanel VerticalAlignment=\"Center\" HorizontalAlignment=\"Left\" MaxWidth=\"256\" Margin=\"24,12,8,12\" Spacing=\"2\">"
                             L"<TextBlock Text=\"Deskboxes\" Style=\"{StaticResource TitleLargeTextBlockStyle}\" Foreground=\"White\"/>"
                             L"<TextBlock Text=\"" + Str(L"homeTag") + L"\" Foreground=\"#E6FFFFFF\" TextWrapping=\"Wrap\"/>"
                             L"<TextBlock Text=\"" + Esc(std::wstring(app.GetNamedString(L"version", L"").c_str())) + L"\" Foreground=\"#B3FFFFFF\" Style=\"{StaticResource CaptionTextBlockStyle}\" Margin=\"0,4,0,0\"/>"
                             L"</StackPanel></Grid></Grid>";
            // Setup, offered once to someone who had Deskboxes before it came (round 35).
            // (One accent button on the page: setup's, else the update's, else Sort now.)
            bool setupOffer = !app.GetNamedBoolean(L"setupOffered", true), updateReady = false;
            if (setupOffer)
                x += L"<InfoBar IsOpen=\"True\" IsClosable=\"False\" Severity=\"Informational\" Margin=\"0,0,0,8\" Title=\"" + Str(L"setupOfferTitle") + L"\" Message=\"" + Str(L"setupOfferText") +
                     L"\"><InfoBar.Content><StackPanel Orientation=\"Horizontal\" Spacing=\"8\" Margin=\"0,0,0,12\"><Button x:Name=\"HomeSetupRun\" Style=\"{StaticResource AccentButtonStyle}\" Content=\"" + Str(L"setupOfferRun") +
                     L"\"/><Button x:Name=\"HomeSetupLater\" Content=\"" + Str(L"setupOfferLater") + L"\"/></StackPanel></InfoBar.Content></InfoBar>";
            // A downloaded update: say so here too, with its button.
            {
                auto st = g.data.GetNamedObject(L"update", JsonObject()).GetNamedObject(L"status", JsonObject());
                updateReady = st.GetNamedString(L"state", L"") == L"ready";
                if (updateReady)
                    x += L"<InfoBar IsOpen=\"True\" IsClosable=\"False\" Severity=\"Informational\" Margin=\"0,0,0,8\" Title=\"" +
                         Fill(Str(L"updReady"), L"{v}", Esc(st.GetNamedString(L"latest", L"").c_str())) + L"\" Message=\"" + Str(L"updReadyDesc") +
                         L"\"><InfoBar.ActionButton><Button x:Name=\"HomeUpdate\"" + std::wstring(setupOffer ? L"" : L" Style=\"{StaticResource AccentButtonStyle}\"") + L" Content=\"" + Str(L"updRestart") + L"\"/></InfoBar.ActionButton></InfoBar>";
            }
            // Quick actions.
            auto action = [](const wchar_t* name, const wchar_t* glyph, const wchar_t* text, bool accent)
            {
                return std::wstring(L"<Button x:Name=\"") + name + L"\"" + (accent ? L" Style=\"{StaticResource AccentButtonStyle}\"" : L"") +
                       L" AutomationProperties.Name=\"" + Str(text) + L"\"><StackPanel Orientation=\"Horizontal\" Spacing=\"8\"><FontIcon Glyph=\"" + glyph + L"\" FontSize=\"14\"/><TextBlock Text=\"" + Str(text) + L"\"/></StackPanel></Button>";
            };
            auto rules = g.data.GetNamedObject(L"sorting", JsonObject()).GetNamedArray(L"rules", JsonArray());
            x += L"<Grid Tag=\"Flow\" ColumnSpacing=\"8\" Margin=\"0,4,0,0\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                 L"<Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions><Grid>" + action(L"HomeSort", L"&#xE8CB;", rules.Size() ? L"sortNowButtonLong" : L"sortTemplateButtonLong", !setupOffer && !updateReady) +
                 L"</Grid><Grid Grid.Column=\"1\">" + action(L"HomeSave", L"&#xE74E;", L"saveNow", false) + L"</Grid><Grid Grid.Column=\"2\">" + action(L"HomeRules", L"&#xE71C;", L"pageRules", false) + L"</Grid></Grid>";
            // Your desktop: the page's map and the counts (every page's boxes and icons).
            {
                auto pages = g.data.GetNamedObject(L"pages", JsonObject());
                auto list = pages.GetNamedArray(L"list", JsonArray());
                size_t nBoxes = 0, nIcons = 0;
                for (auto const& v : list)
                {
                    auto o = v.GetObject();
                    nBoxes += (size_t)o.GetNamedNumber(L"boxes", 0);
                    nIcons += (size_t)o.GetNamedNumber(L"icons", 0);
                }
                if (list.Size() == 0) nBoxes = g.data.GetNamedArray(L"boxes", JsonArray()).Size();
                // The map is a part of its own (see PutMap): a box moved or resized changes it
                // alone, and the page around it stays as it is.
                std::wstring map = DeskMap();
                g_mapNext = map;
                if (!map.empty()) map = L"<Border x:Name=\"HomeMap\"/>";
                x += Section(Str(L"homeDesktop"));
                x += L"<Grid ColumnSpacing=\"8\"" + std::wstring(map.empty() ? L"" : L" Tag=\"Flow|476\"") + L"><Grid.ColumnDefinitions><ColumnDefinition Width=\"3*\"/><ColumnDefinition Width=\"2*\"/></Grid.ColumnDefinitions>"
                     L"<Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>";
                if (!map.empty())
                    x += L"<Border Style=\"{StaticResource DbxTilePanelStyle}\" Padding=\"12\">"
                         L"<StackPanel Spacing=\"8\">" + map + (g.data.GetNamedArray(L"boxes", JsonArray()).Size() ? L"<TextBlock Text=\"" + Str(L"homeMapHint") +
                         L"\" Style=\"{StaticResource DbxCaptionTextStyle}\"/>" : L"") + L"</StackPanel></Border>";
                x += std::wstring(L"<Grid Grid.Column=\"") + (map.empty() ? L"0\" Grid.ColumnSpan=\"2" : L"1") + L"\" RowSpacing=\"8\" ColumnSpacing=\"8\">"
                     L"<Grid.RowDefinitions><RowDefinition Height=\"*\"/><RowDefinition Height=\"*\"/></Grid.RowDefinitions>"
                     L"<Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>" +
                     Stat(L"boxes", nBoxes, L"statBoxes", L"boxes", 0, 0) + Stat(L"icons", nIcons, L"statIcons", L"icons", 0, 1) +
                     Stat(L"pages", std::max<size_t>(1, list.Size()), L"statPages", L"pages", 1, 0) + Stat(L"rules", rules.Size(), L"statRules", L"rules", 1, 1) + L"</Grid></Grid>";
            }
            // Features.
            x += Section(Str(L"navFeatures"));
            // The tiles fill the row (Wire sets ItemWidth from the width; about 240 to 480 each), so
            // their right edge lines up with the banner's. The -8 takes back the last one's gap.
            x += L"<VariableSizedWrapGrid x:Name=\"Tiles\" Orientation=\"Horizontal\" ItemWidth=\"230\" ItemHeight=\"228\" Margin=\"0,0,-8,0\">";
            // How many of a feature there are, beside its name (none: nothing shown).
            auto count = [&](const std::wstring& tag) -> size_t
            {
                if (tag == L"rules") return rules.Size();
                if (tag == L"saved") return g.data.GetNamedObject(L"saved", JsonObject()).GetNamedArray(L"list", JsonArray()).Size();
                if (tag == L"folder") return g.data.GetNamedObject(L"folderBoxes", JsonObject()).GetNamedArray(L"list", JsonArray()).Size();
                return 0;
            };
            for (auto const& t : kTiles)
            {
                std::wstring tag = t.page, title = Str(t.title), desc = Str(t.desc);
                // The button is the tile's background and click target; the picture and the text lie
                // over it and let clicks through. The switch (not in the button, so switching it doesn't
                // open the page) has its own column in the title row, so it never covers the
                // description however the text wraps (it was placed over the tile at a fixed spot and
                // ran into the description with larger text, round 10).
                // The tile's own clip, at its picture's size (the page's big one, shrunk by the player,
                // came out softer than the picture); the big one where a tile has none.
                std::wstring clip = std::wstring(L"t_") + t.pic;
                if (!HasClip(clip.c_str())) clip = t.pic;
                std::wstring picture = Pic(std::wstring(L"t_") + t.pic, L"", L"7,7,0,0", clip.c_str(), L"t_" + tag);
                if (tag == L"blend")
                    picture += Pic(L"t_blended", L"", L"7,7,0,0", L"t_blended", L"t_blended");
                x += L"<Grid x:Name=\"TileG_" + tag + L"\" Margin=\"0,0,8,8\">"
                     L"<Button x:Name=\"Tile_" + tag + L"\" AutomationProperties.Name=\"" + title + L"\" AutomationProperties.HelpText=\"" + desc +
                     L"\" Style=\"{StaticResource DbxTileButtonStyle}\" Padding=\"0\"/>"
                     L"<Grid Margin=\"1\"><Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"*\"/></Grid.RowDefinitions>"
                     L"<Viewbox IsHitTestVisible=\"False\"><Grid Width=\"448\" Height=\"252\">" + picture + L"</Grid></Viewbox>"
                     L"<Grid Grid.Row=\"1\" Margin=\"14,10,10,0\" ColumnSpacing=\"8\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                     L"<TextBlock Text=\"" + title + L"\" Style=\"{StaticResource BodyStrongTextBlockStyle}\" VerticalAlignment=\"Center\" TextWrapping=\"Wrap\" MaxLines=\"2\" TextTrimming=\"CharacterEllipsis\" IsHitTestVisible=\"False\"/>";
                if (size_t n = count(tag))
                    x += L"<Border Grid.Column=\"1\" Background=\"{ThemeResource SubtleFillColorSecondaryBrush}\" CornerRadius=\"9\" Padding=\"7,1\" MinWidth=\"20\" VerticalAlignment=\"Center\" IsHitTestVisible=\"False\">"
                         L"<TextBlock x:Name=\"Badge_" + tag + L"\" Text=\"" + std::to_wstring(n) + L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" HorizontalAlignment=\"Center\"/></Border>";
                if (t.scope)
                    x += L"<ToggleSwitch x:Name=\"HomeT_" + tag + L"\" AutomationProperties.Name=\"" + title + L"\" Grid.Column=\"2\" OnContent=\"\" OffContent=\"\" MinWidth=\"0\" Width=\"40\" VerticalAlignment=\"Center\" Margin=\"0,-12,0,-12\"" +
                         std::wstring(TileOn(t) ? L" IsOn=\"True\"" : L"") + L"/>";
                else
                    x += L"<FontIcon Grid.Column=\"2\" Glyph=\"&#xE76C;\" FontSize=\"12\" VerticalAlignment=\"Center\" Margin=\"0,0,6,0\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" IsHitTestVisible=\"False\"/>";
                x += L"</Grid><TextBlock Grid.Row=\"2\" Margin=\"14,2,14,10\" Text=\"" + desc + L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\""
                     L" TextWrapping=\"Wrap\" MaxLines=\"2\" TextTrimming=\"CharacterEllipsis\" IsHitTestVisible=\"False\"/></Grid></Grid>";
            }
            x += L"</VariableSizedWrapGrid>";
            // Shortcuts: small cards, two to a row, what it does over its keys (side by side, a long
            // "how" squeezed the name into three lines).
            auto row = [](const std::wstring& what, const std::wstring& keys, bool prose = false)
            {
                return L"<StackPanel Spacing=\"6\" VerticalAlignment=\"Center\"><TextBlock Text=\"" + what + L"\" TextWrapping=\"Wrap\"/>"
                       + (prose ? keys : L"<StackPanel Orientation=\"Horizontal\" Spacing=\"4\">" + keys + L"</StackPanel>") + L"</StackPanel>";
            };
            auto words = [](const wchar_t* key)
            {
                return L"<TextBlock TextWrapping=\"Wrap\" Text=\"" + Str(key) + L"\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" VerticalAlignment=\"Center\"/>";
            };
            auto rollup = g.data.GetNamedObject(L"rollup", JsonObject());
            bool hide = g.data.GetNamedObject(L"hide", JsonObject()).GetNamedBoolean(L"doubleClick", false);
            // Searching is typing; Ctrl+F does the same and comes second (round 11: two rows read as
            // if Ctrl+F were for searching from inside an app).
            std::vector<std::wstring> rows = { row(Str(L"scSearch"), words(L"scTypeHow") + words(L"scOr") + Key(L"Ctrl") + Key(L"F")),
                                               row(Str(L"scUndo"), Key(L"Ctrl") + Key(L"Z")), row(Str(L"scRedo"), Key(L"Ctrl") + Key(L"Y")),
                                               row(Str(L"scRename"), Key(L"F2")) };
            if (rollup.GetNamedBoolean(L"doubleClick", true)) rows.push_back(row(Str(L"scRoll"), words(L"scRollHow"), true));
            if (hide) rows.push_back(row(Str(L"scHide"), words(L"scHideHow"), true));
            {
                std::wstring hk = g.data.GetNamedObject(L"above", JsonObject()).GetNamedString(L"hotkey", L"win+shift+d").c_str();
                if (!hk.empty())
                {
                    std::wstring caps;
                    size_t at = 0;
                    while (at <= hk.size())
                    {
                        size_t e = hk.find(L'+', at);
                        if (e == std::wstring::npos) e = hk.size();
                        std::wstring k = hk.substr(at, e - at);
                        if (!k.empty()) k[0] = towupper(k[0]);
                        caps += Key(k);
                        at = e + 1;
                    }
                    rows.push_back(row(Str(L"scAbove"), caps));
                }
            }
            if (g.data.GetNamedObject(L"pages", JsonObject()).GetNamedBoolean(L"enabled", true) && g.data.GetNamedObject(L"pages", JsonObject()).GetNamedBoolean(L"altKeys", true))
                rows.push_back(row(Str(L"scPages"), Key(L"Alt") + Key(L"&#x2190;") + Key(L"&#x2192;")));
            std::vector<std::wstring> cards;
            for (auto const& c : rows) cards.push_back(L"<Border Style=\"{StaticResource DbxTilePanelStyle}\" Padding=\"16,12\">" + c + L"</Border>");
            x += L"<StackPanel x:Name=\"HomeMore\">" + Section(Str(L"shortcutsHead")) +
                 TileGrid(cards, 2, 310) + L"</StackPanel>";
            return x;
        }

        // The pages, in the navigation's order. `group`: under the Look entry; `feature`: under
        // the Features heading, with a picture and what it does at the top (`hero`).
        // ------------------------------------------------------------ Look > Menus
        JsonObject MenuData() { return g.data.GetNamedObject(L"menu", JsonObject()); }

        constexpr const wchar_t* kMenuRoles[] = {
            L"bg", L"text", L"subtext", L"icon", L"hover", L"hoverText", L"pressed", L"border", L"separator", L"check", L"disabled"
        };

        struct MenuNumber { const wchar_t* key; const wchar_t* title; const wchar_t* glyph; double lo, hi, step; };
        constexpr MenuNumber kMenuNumbers[] = {
            { L"radius", L"menuRadius", L"&#xE71A;", 0, 24, 1 },
            { L"itemRadius", L"menuItemRadius", L"&#xE71A;", 0, 20, 1 },
            { L"borderW", L"menuBorder", L"&#xE739;", 0, 4, 0.5 },
            { L"itemHeight", L"menuItemHeight", L"&#xE740;", 22, 48, 1 },
            { L"padding", L"menuPadding", L"&#xE7A8;", 0, 12, 1 },
            { L"fontSize", L"menuFontSize", L"&#xE8D2;", 10, 22, 1 },
            { L"opacity", L"menuOpacity", L"&#xE81E;", 20, 100, 5 },
        };

        constexpr const wchar_t* kMenuSampleIcons[] = {
            L"&#xE8A9;", L"&#xE8CB;", L"&#xE72C;", L"&#xE77F;", L"&#xE710;", L"&#xE7F4;", L"&#xE713;"
        };

        std::wstring MenuTileName(const std::wstring& id)
        {
            std::wstring name = L"MenuDesign_" + id;
            std::replace(name.begin(), name.end(), L'-', L'_');
            return name;
        }

        std::wstring MenuTile(JsonObject const& preset)
        {
            std::wstring id = preset.GetNamedString(L"id").c_str();
            auto title = Str((L"mdes_" + id).c_str());
            // A few entries of the menu in that design, at three quarters of its size.
            constexpr double k = 0.75;
            auto opacity = preset.GetNamedBoolean(L"blur", true) ? preset.GetNamedNumber(L"opacity", 0.9) : 1.0;
            auto radius = Num(preset.GetNamedNumber(L"radius", 8) * k);
            // (On Glass: its font, no icons, and the marked one in the accent color.)
            const bool glass = preset.GetNamedBoolean(L"glass", false);
            auto row = [&](size_t i, const wchar_t* fill)
            {
                if (glass)
                    return L"<Border Background=\"" + std::wstring(i == 4 ? L"{ThemeResource AccentFillColorDefaultBrush}" : L"Transparent") + L"\" Height=\"18\" CornerRadius=\"6\"><TextBlock Margin=\"8,0\" VerticalAlignment=\"Center\" FontSize=\"10.5\" FontFamily=\"" +
                           dbx::GlassFont() + L"\" TextTrimming=\"CharacterEllipsis\" Foreground=\"{ThemeResource " + (i == 4 ? L"TextOnAccentFillColorPrimaryBrush" : L"TextFillColorPrimaryBrush") + L"}\" Text=\"" + Str((L"menuS" + std::to_wstring(i + 1)).c_str()) + L"\"/></Border>";
                return L"<Border Background=\"" + std::wstring(fill) + L"\" Height=\"" + Num(preset.GetNamedNumber(L"itemHeight", 32) * k) + L"\" CornerRadius=\"" + Num(preset.GetNamedNumber(L"itemRadius", 4) * k) +
                       L"\"><StackPanel Orientation=\"Horizontal\" Spacing=\"7\" Margin=\"8,0\" VerticalAlignment=\"Center\"><FontIcon Glyph=\"" + kMenuSampleIcons[i] + L"\" FontSize=\"11\" Foreground=\"{ThemeResource TextFillColorPrimaryBrush}\"/><TextBlock FontSize=\"10.5\" Text=\"" +
                       Str((L"menuS" + std::to_wstring(i + 1)).c_str()) + L"\"/></StackPanel></Border>";
            };
            // (In the window's own theme, as the menus are.)
            auto img = [&](const wchar_t* theme, const wchar_t* rgb, const wchar_t* line)
            {
                return std::wstring(L"<ResourceDictionary x:Key=\"") + theme + L"\"><SolidColorBrush x:Key=\"Bg\" Color=\"" + Argb(opacity, rgb) + L"\"/><SolidColorBrush x:Key=\"Ln\" Color=\"" + line + L"\"/></ResourceDictionary>";
            };
            auto picture = L"<Viewbox StretchDirection=\"DownOnly\" Margin=\"8\"><Grid Width=\"122\"><Grid.Resources><ResourceDictionary><ResourceDictionary.ThemeDictionaries>" +
                img(L"Default", L"2C2C2C", L"#59FFFFFF") + img(L"Dark", L"2C2C2C", L"#59FFFFFF") + img(L"Light", L"F9F9F9", L"#59000000") + L"</ResourceDictionary.ThemeDictionaries></ResourceDictionary></Grid.Resources>" +
                (opacity < 1 ? Frost(L"", radius) : std::wstring()) + L"<Border Background=\"{ThemeResource Bg}\" BorderBrush=\"{ThemeResource Ln}\" BorderThickness=\"" +
                Num(preset.GetNamedNumber(L"borderW", 1)) + L"\" CornerRadius=\"" + radius + L"\" Padding=\"" + Num(preset.GetNamedNumber(L"padding", 0) * k + 2) + L"\"><StackPanel>" +
                row(4, L"{ThemeResource SubtleFillColorSecondaryBrush}") + row(2, L"Transparent") + row(3, L"Transparent") + L"</StackPanel></Border></Grid></Viewbox>";
            return PresetTile(MenuTileName(id), title, picture, L"menus", L" Height=\"116\"");
        }

        std::wstring PageMenus()
        {
            auto m = MenuData();
            auto colors = m.GetNamedObject(L"colors", JsonObject());
            std::wstring palette = m.GetNamedString(L"palette", L"windows").c_str();
            Appearance layout;
            auto& x = layout.rows;
            std::wstring sample = LR"(<Viewbox StretchDirection="DownOnly" Margin="16"><Grid MinWidth="208" MaxWidth="320">
                    <Border x:Name="MenuSampleShadow" Height="8" VerticalAlignment="Bottom" CornerRadius="0,0,8,8" IsHitTestVisible="False">
                        <Border.Background><LinearGradientBrush StartPoint="0,0" EndPoint="0,1">
                            <GradientStop Color="#24000000" Offset="0"/><GradientStop Color="#00000000" Offset="1"/>
                        </LinearGradientBrush></Border.Background>
                    </Border>
                    )" + Frost(L"MenuFrost", L"8") + LR"(<Border x:Name="MenuSample" BackgroundSizing="InnerBorderEdge"><StackPanel>)";
            for (size_t i = 0; i < std::size(kMenuSampleIcons); ++i)
            {
                auto n = std::to_wstring(i);
                if (i == 4) sample += L"<Border x:Name=\"MenuSampleRule\" Height=\"1\" Margin=\"5,3\"/>";
                auto overlay = [&](const wchar_t* state)
                {
                    return std::wstring(L"<Border x:Name=\"MenuSample") + state + n + L"\" Opacity=\"0\" IsHitTestVisible=\"False\">"
                           L"<Border.OpacityTransition><ScalarTransition Duration=\"0:0:0.083\"/></Border.OpacityTransition></Border>";
                };
                sample += L"<Border x:Name=\"MenuSampleRow" + n + L"\" Background=\"Transparent\"><Grid>" +
                    overlay(L"Hover") + overlay(L"Press") + L"<Grid x:Name=\"MenuSampleIn" + n + L"\" ColumnSpacing=\"9\" Padding=\"10,0\" IsHitTestVisible=\"False\">"
                    L"<Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                    L"<FontIcon x:Name=\"MenuSampleIcon" + n + L"\" Glyph=\"" + kMenuSampleIcons[i] + L"\" FontSize=\"16\"/>"
                    L"<TextBlock x:Name=\"MenuSampleText" + n + L"\" Grid.Column=\"1\" VerticalAlignment=\"Center\" TextTrimming=\"CharacterEllipsis\" Text=\"" +
                    Str((L"menuS" + std::to_wstring(i + 1)).c_str()) + L"\"/>";
                if (i < 2)
                    sample += L"<FontIcon x:Name=\"MenuSampleHint" + n + L"\" Grid.Column=\"2\" Glyph=\"&#xE76C;\" FontSize=\"11\"/>";
                if (i == 5)
                    sample += L"<FontIcon x:Name=\"MenuSampleHint" + n + L"\" Grid.Column=\"2\" Glyph=\"&#xE73E;\" FontSize=\"14\"/>";
                // Shortcuts, as the real menu shows them (Paste's dimmed with it).
                if (i == 2 || i == 3)
                    sample += L"<TextBlock x:Name=\"MenuSampleKey" + n + L"\" Grid.Column=\"2\" VerticalAlignment=\"Center\" FontSize=\"12\" Text=\"" + std::wstring(i == 2 ? L"F5" : L"Ctrl+V") + L"\"/>";
                sample += L"</Grid></Grid></Border>";
            }
            x = PreviewBack(L"menus", L"Height=\"300\" AutomationProperties.AccessibilityView=\"Raw\"", sample + L"</StackPanel></Border></Grid></Viewbox>") + Caption(Str(L"menuTry"));
            if (g.data.GetNamedObject(L"app", JsonObject()).GetNamedBoolean(L"explorerMenus", false)) x += Note(Str(L"menuClassicNote"));

            x += Card(L"&#xE768;", Str(L"menuInstantOpen"), L"", Toggle(L"MenuInstantOpen", m.GetNamedBoolean(L"instantOpen", true)));
            x += Section(Str(L"lookStyle"));
            std::vector<std::wstring> tiles;
            for (auto const& v : m.GetNamedArray(L"designs", JsonArray())) tiles.push_back(MenuTile(v.GetObject()));
            x += TileGrid(tiles, 4, 146);

            std::wstring selected = m.GetNamedString(L"colorPreset", palette).c_str();
            auto items = PaletteItems(selected, true);
            // After a manual override, selecting the base preset again must be possible.
            if (selected.empty()) items += Opt(L"", Str(L"menuCustomColors"), true);
            x += Card(L"&#xE790;", Str(L"colorPalette"), Str(L"menuPaletteDesc"), ComboOf(L"MenuPalette", items));
            x += AccentCard(L"MenuAccent", Str(L"menuAccentDesc"), m.GetNamedArray(L"accents", JsonArray()), m.GetNamedString(L"accent", L"").c_str(), palette != L"windows");
            {
                Need need(palette != L"ctp-auto", NeedPick(L"colorPalette", Str(L"mpal_ctp-auto")));
                x += Card(L"&#xE793;", Str(L"menuDarkFlavor"), Str(L"menuDarkFlavorDesc"),
                        Combo(L"MenuDarkFlavor", m.GetNamedString(L"darkFlavor", L"mocha").c_str(),
                            { { L"frappe", Str(L"mpal_ctp-frappe") }, { L"macchiato", Str(L"mpal_ctp-macchiato") }, { L"mocha", Str(L"mpal_ctp-mocha") } }));
            }

            layout.Customize(L"MenuColorsGrp", L"&#xE790;", L"menuCustomColors");
            x = WNote(Str(L"menuColorsNote"));
            std::vector<Swatch> swatches{ { L"", Mark(L"&#xE790;"), Str(L"menuFromPreset") } };
            for (auto const& v : m.GetNamedArray(L"named", JsonArray()))
            {
                auto pair = v.GetArray();
                std::wstring rgb = pair.GetStringAt(1).c_str();
                swatches.push_back({ rgb, Dot(rgb), PaletteColor(pair.GetStringAt(0).c_str()) });
            }
            for (auto role : kMenuRoles)
                x += Card(L"&#xE790;", Str((std::wstring(L"menuC_") + role).c_str()), L"",
                          ColorField(std::wstring(L"MenuColor_") + role, colors.GetNamedString(role, L"").c_str(), swatches));

            auto num = [&](MenuNumber const& n)
            {
                auto d = Def(L"menu", n.key, 0);
                auto v = m.GetNamedNumber(n.key, d);
                std::wstring name = std::wstring(L"Menu_") + n.key;
                bool opacity = wcscmp(n.key, L"opacity") == 0;
                Need need(opacity && !m.GetNamedBoolean(L"blur", true), NeedOn(L"menuBlur"));
                return Card(n.glyph, Str(n.title), L"",
                            // (Kept as an opacity, shown as transparency, as for boxes.)
                            opacity ? Percent(name, 1.0 - v, 1.0 - d, 100 - n.hi, 100 - n.lo, n.step)
                                    : NumSlider(name, v, n.lo, n.hi, n.step, L"px", d));
            };
            layout.Customize(L"MenuShapeGrp", L"&#xE71A;", L"menuSecShape");
            for (size_t i = 0; i < 5; ++i) x += num(kMenuNumbers[i]);
            layout.Customize(L"MenuTextGrp", L"&#xE8D2;", L"menuSecText");
            x += Card(L"&#xE8D2;", Str(L"menuFont"), L"", FontBox(L"MenuFont", m.GetNamedString(L"font", L"").c_str(), L"menuFontDefault"));
            x += num(kMenuNumbers[5]);
            x += Card(L"&#xE8B9;", Str(L"menuIcons"), L"", Toggle(L"MenuIcons", m.GetNamedBoolean(L"icons", true)));
            {
                std::vector<Swatch> v{ { L"", Mark(L"&#xE790;"), Str(L"menuIconAccentAuto") }, { L"windows", Dot(L"#0078D4"), Str(L"menuIconAccentWindows") } };
                for (auto const& c : m.GetNamedArray(L"named", JsonArray()))
                {
                    auto pair = c.GetArray();
                    std::wstring rgb = pair.GetStringAt(1).c_str();
                    v.push_back({ rgb, Dot(rgb), PaletteColor(pair.GetStringAt(0).c_str()) });
                }
                // (On glass they are in the color of the text.)
                Need need(m.GetNamedBoolean(L"glass", false), NeedNot(L"lookStyle", Str(L"mdes_liquid")));
                Need shown(!m.GetNamedBoolean(L"icons", true), NeedOn(L"menuIcons"));
                x += Card(L"&#xE790;", Str(L"menuIconAccent"), Str(L"menuIconAccentDesc"), ColorField(L"MenuIconAccent", m.GetNamedString(L"iconAccent", L"").c_str(), v));
            }
            layout.Customize(L"MenuSurfaceGrp", L"&#xE81E;", L"menuSecSurface");
            // (Glass is as blurred as it is frosted.)
            if (m.GetNamedBoolean(L"glass", false))
                x += Card(L"&#xE81E;", Str(L"frost"), L"", FrostSlider(L"MenuFrostiness", m.GetNamedNumber(L"clear", 0.5), 0.5));
            else
            {
                x += num(kMenuNumbers[6]);
                x += Card(L"&#xE8B9;", Str(L"menuBlur"), L"", Toggle(L"MenuBlur", m.GetNamedBoolean(L"blur", true)));
            }
            x += Card(L"&#xE81E;", Str(L"menuShadow"), L"", Toggle(L"MenuShadow", m.GetNamedBoolean(L"shadow", true)));
            auto page = layout.Finish();
            page += Card(L"&#xE777;", Str(L"menuReset"), Str(L"menuResetDesc"), Btn(L"MenuReset", Str(L"menuResetBtn")));
            return page;
        }

        // ------------------------------------------------------------ the window's faces
        // Besides Settings the window shows three faces of its own (round 35, docs/UI-REWORK.md):
        // box or widget settings, the gallery and setup ("welcome"). A face is a page shown
        // without the navigation, in a window sized for it; everything else (cards, wiring,
        // refreshing in place) is a page's.
        // The open tab of box `id` in `data` (0: no such box).
        long long OpenTab(JsonObject const& data, long long id)
        {
            for (auto const& b : data.GetNamedArray(L"boxes", JsonArray()))
                if (b.ValueType() == JsonValueType::Object && (long long)b.GetObject().GetNamedNumber(L"id", 0) == id)
                    return (long long)b.GetObject().GetNamedNumber(L"tabId", 0);
            return 0;
        }
        // The tab Box settings are asked for: the one said, else the box's open one.
        long long FocusTab(JsonObject const& data)
        {
            if (data.HasKey(L"focusTab") && data.GetNamedValue(L"focusTab").ValueType() == JsonValueType::Number) return (long long)data.GetNamedNumber(L"focusTab");
            return OpenTab(data, (long long)data.GetNamedNumber(L"focusBox", 0));
        }
        // What a face's window is for: a widget's settings are another window than another widget's, and
        // a box's than another box's, also in one group (`id`: its tab's).
        std::wstring FaceKey(const std::wstring& tag, long long id)
        {
            return tag == L"boxsettings" || tag == L"widgetsettings" ? tag + L":" + std::to_wstring(id) : tag;
        }
        // The state of the window for it: the one open, else a new one.
        State* FaceState(const std::wstring& key)
        {
            for (auto const& s : g_states)
                if (s->face == key) return s.get();
            g_states.push_back(std::make_unique<State>());
            g_states.back()->face = key;
            return g_states.back().get();
        }

        bool IsFace(const std::wstring& tag) { return tag == L"boxsettings" || tag == L"widgetsettings" || tag == L"gallery" || tag == L"welcome"; }

        // Two or more buttons side by side in a card.
        std::wstring Buttons(const std::wstring& inside)
        {
            return L"<StackPanel Orientation=\"Horizontal\" Spacing=\"8\">" + inside + L"</StackPanel>";
        }

        // The box Box settings is for (null: it is gone): found by its tab, wherever that is now.
        JsonObject FaceBoxData()
        {
            auto is = [](JsonObject const& o) { return (long long)o.GetNamedNumber(L"tabId", 0) == g.faceTab; };
            for (auto const& b : g.data.GetNamedArray(L"boxes", JsonArray()))
            {
                if (b.ValueType() != JsonValueType::Object) continue;
                if (is(b.GetObject())) return b.GetObject();
                for (auto const& other : b.GetObject().GetNamedArray(L"others", JsonArray()))
                    if (other.ValueType() == JsonValueType::Object && is(other.GetObject())) return other.GetObject();
            }
            return nullptr;
        }

        // Box settings: everything about one box, that its menu had (General, Appearance,
        // Behavior, View and sorting, its folder). Its controls send what the menu entries sent.
        std::wstring PageBoxFace()
        {
            auto o = FaceBoxData();
            if (!o) return Note(Str(L"bsGone"));
            std::wstring n = std::to_wstring(g.faceBox), p = L"Box" + n;
            bool folder = o.GetNamedBoolean(L"folder", false);
            auto tabs = o.GetNamedArray(L"tabs", JsonArray());
            auto locks = o.GetNamedObject(L"locks", JsonObject());
            bool all = g.data.GetNamedObject(L"app", JsonObject()).GetNamedBoolean(L"lockAll", false);
            bool multi = tabs.Size() > 1, tabsLocked = locks.GetNamedBoolean(L"tabs", false) || all;
            auto lockCard = [&](const wchar_t* glyph, const wchar_t* title, const wchar_t* desc, const wchar_t* name, bool on)
            {
                Need need(all, NeedOff(L"lockAll", L"pageLocks"));
                return Card(glyph, Str(title), desc ? Str(desc) : L"", Toggle(name, all || on));
            };
            auto iconLock = lockCard(L"&#xE8B3;", L"bsLockIcons", L"bsLockIconsDesc", L"BsLock_icons", locks.GetNamedBoolean(L"icons", false));
            uint32_t active = std::min<uint32_t>((uint32_t)o.GetNamedNumber(L"active", 0), tabs.Size() ? tabs.Size() - 1 : 0);
            std::wstring x;

            x += Section(Str(L"bsGeneral"));
            x += Card(L"&#xE8AC;", Str(L"boxTitle"), L"", TextField(p + L"Title", Esc(o.GetNamedString(L"title", L"").c_str())));
            if (multi) x += iconLock;
            {
                Need every(all, NeedOff(L"lockAll", L"pageLocks"));
                Need need(tabsLocked, NeedOff(L"bsLockTabs"));
                x += Card(L"&#xE8F1;", Str(L"bsTabs"), tabs.Size() <= 1 ? Str(L"bsTabsOne") : Fill(Str(L"bsTabsDesc"), L"{n}", std::to_wstring(tabs.Size())), Btn(L"BsAddTab", Str(L"bsAddTab"), !tabsLocked), L"BsTabsN");
                if (multi)
                {
                    x += Card(L"&#xE8A7;", Str(L"bsTabMore"), Str(L"bsTabMoreDesc"),
                              Buttons(Btn(L"BsSplit", Str(L"bsSplit"), !tabsLocked) + Btn(L"BsRemoveTab", Str(L"bsRemoveTab"), !tabsLocked)));
                }
            }
            auto pages = g.data.GetNamedObject(L"pages", JsonObject());
            {
                Need need(!pages.GetNamedBoolean(L"enabled", false), NeedOn(L"pagesOn", L"pagePages"));
                Need stays(locks.GetNamedBoolean(L"position", false), NeedOff(L"bsLockPos"));
                double cur = pages.GetNamedNumber(L"current", 0);
                std::wstring items = Opt(L"", Str(L"bsPageHere"), true);
                for (auto const& v : pages.GetNamedArray(L"list", JsonArray()))
                {
                    if (v.ValueType() != JsonValueType::Object) continue;
                    auto pg = v.GetObject();
                    double pid = pg.GetNamedNumber(L"id", 0);
                    if (pid != cur) items += Opt(std::to_wstring((long long)pid), Esc(pg.GetNamedString(L"name", L"").c_str()), false);
                }
                items += Opt(L"new", Str(L"bsPageNew"), false);
                x += Card(L"&#xE7C4;", Str(L"bsMovePage"), multi ? Str(L"bsMoveGroupDesc") : L"", ComboOf(L"BsPage", items));
            }

            x += Section(Str(L"bsAppearance"));
            auto style = o.GetNamedObject(L"style", JsonObject());
            const bool glass = style.GetNamedString(L"material", L"") == L"custom";
            x += MaterialCard(p + L"Material", style.GetNamedString(L"material", L"").c_str());
            x += ClearCard(p + L"Clear", style);
            x += StyleCards(p, style, g.data.GetNamedObject(L"default", JsonObject()), true, glass, L"", glass);
            if (multi)
            {
                auto t = tabs.GetObjectAt(active);
                x += Card(L"&#xE790;", Str(L"bsTabColor"), Str(L"bsTabColorDesc"), ColorBox(L"BsTabColor", t.GetNamedString(L"color", L"").c_str()));
            }
            x += Card(L"&#xE790;", Str(L"tint"), L"", TintBox(L"Tint" + n, o.GetNamedString(L"tint", L"").c_str(), true));
            auto blending = Card(L"&#xE81E;", Str(L"blend"), Str(multi ? L"bsBlendGroup" : L"bsBlendDesc"),
                      Combo(L"Blend" + n, o.GetNamedString(L"blend", L"").c_str(), { { L"", Str(L"blendAll") }, { L"on", Str(L"blendOn") }, { L"off", Str(L"blendOff") } }));
            {
                // (As all boxes, until it is changed here.)
                auto icons = g.data.GetNamedObject(L"icons", JsonObject());
                std::wstring_view blend = o.GetNamedString(L"blend", L"");
                Need need(blend == L"off" || (blend.empty() && !icons.GetNamedBoolean(L"blend", false)), NeedOn(L"blend"));
                const double all = icons.GetNamedNumber(L"blendStrength", 0.8);
                blending += Card(L"&#xE706;", Str(L"blendStrength"), L"", Percent(L"BlendS" + n, o.GetNamedNumber(L"blendStrength", all), all, 10));
            }
            if (!multi) x += blending;
            x += BoxLookCards(o.GetNamedObject(L"look", JsonObject()), multi, style.GetNamedString(L"material", L"") == L"liquid");
            x += Card(L"&#xE8C8;", Str(L"bsCopyLook"), Str(L"bsCopyLookDesc"),
                      Buttons(Btn(L"BsCopy", Str(L"bsCopy")) + Btn(L"BsPaste", Str(L"bsPaste"), g.data.GetNamedBoolean(L"styleClip", false))));

            x += Section(Str(multi ? L"bsShared" : L"bsBehavior"));
            if (multi) x += blending;
            x += lockCard(L"&#xE72E;", L"bsLockPos", nullptr, L"BsLock_position", locks.GetNamedBoolean(L"position", false));
            x += lockCard(L"&#xE740;", L"bsLockSize", nullptr, L"BsLock_size", locks.GetNamedBoolean(L"size", false));
            if (!multi) x += iconLock;
            x += lockCard(L"&#xE8F1;", L"bsLockTabs", L"bsLockTabsDesc", L"BsLock_tabs", tabsLocked);
            {
                x += Card(L"&#xE7B3;", Str(L"bsStay"), Str(L"bsStayDesc"), Toggle(L"Stay" + n, o.GetNamedBoolean(L"stayVisible", false)));
            }
            if (o.GetNamedBoolean(L"atEdge", false) || o.GetNamedBoolean(L"keepOpen", false))
                x += Card(L"&#xE8A0;", Str(L"bsKeepOpen"), Str(L"bsKeepOpenDesc"), Toggle(L"KeepOpen" + n, o.GetNamedBoolean(L"keepOpen", false)));

            x += Section(Str(L"bsViewSort"));
            std::wstring view = o.GetNamedString(L"view", L"").c_str();
            x += Card(L"&#xE8A9;", Str(L"bsView"), L"",
                      Combo(L"BsView", view, { { L"xl", Str(L"vXl") }, { L"large", Str(L"vLarge") }, { L"medium", Str(L"vMedium") }, { L"small", Str(L"vSmall") },
                                               { L"list", Str(L"vList") }, { L"details", Str(L"vDetails") }, { L"tiles", Str(L"vTiles") }, { L"covers", Str(L"vCovers") },
                                               { L"desktop", Str(L"vDesktop") } }));
            x += Card(L"&#xE8B9;", Str(L"bsViewAll"), Str(L"bsViewAllDesc"), Btn(L"BsViewAll", Str(L"bsViewAllBtn"), !view.empty()));
            x += Card(L"&#xE8CB;", Str(L"bsSortBy"), Str(L"bsSortByDesc"),
                      L"<ComboBox x:Name=\"BsSortBy\" Width=\"" + std::to_wstring(kCtlW) + L"\" HorizontalAlignment=\"Right\" PlaceholderText=\"" + Str(L"bsSortPick") + L"\">" +
                          Opt(L"name", Str(L"sName"), false) + Opt(L"size", Str(L"sSize"), false) + Opt(L"type", Str(L"sType"), false) + Opt(L"modified", Str(L"sDate"), false) + L"</ComboBox>");
            if (!folder)
            {
                x += Card(L"&#xE8D2;", Str(L"pageAz"), Str(L"bsAzDesc"), Toggle(L"BsAz", o.GetNamedBoolean(L"az", false)));
                // What goes into this tab: the Sorting rules page's own rules, those for this tab
                // (made, changed and removed here as there), and where new icons go.
                double tabId = o.GetNamedNumber(L"tabId", 0);
                std::wstring tabName = multi && tabs.GetAt(active).ValueType() == JsonValueType::Object ? Esc(tabs.GetObjectAt(active).GetNamedString(L"title", L"").c_str()) : L"";
                x += Section(multi ? Fill(Str(L"bsSortTab"), L"{name}", tabName) : Str(L"bsSortBox"));
                x += Card(L"&#xE896;", Str(L"bsNewHere"), Str(L"bsNewHereDesc"), Toggle(L"BsNewHere", o.GetNamedBoolean(L"newHere", false)));
                auto rules = g.data.GetNamedObject(L"sorting", JsonObject()).GetNamedArray(L"rules", JsonArray());
                int mine = 0;
                for (uint32_t i = 0; i < rules.Size(); i++)
                    if (rules.GetAt(i).ValueType() == JsonValueType::Object && rules.GetObjectAt(i).GetNamedNumber(L"target", 0) == tabId)
                    {
                        x += RuleCard(rules.GetObjectAt(i), i, rules.Size());
                        mine++;
                    }
                if (!mine) x += Note(Str(L"bsNoRules"));
                x += AddButton(L"BsAddRule", Str(L"addRule"), tabId > 0);
            }
            if (folder)
            {
                x += Section(Str(L"bsFolder"));
                x += Card(L"&#xE8B7;", Str(L"bsFolderShown"), Esc(o.GetNamedString(L"folderPath", L"").c_str()),
                          Buttons((o.GetNamedBoolean(L"inSub", false) ? Btn(L"BsFolderUp", Str(L"bsFolderUp")) : std::wstring()) + Btn(L"BsFolderChange", Str(L"bsFolderChange"))));
                x += Card(L"&#xEC50;", Str(L"bsFolderOpen"), L"", Btn(L"BsFolderOpen", Str(L"bsFolderOpenBtn")));
            }
            x += L"<Grid Margin=\"0,8,0,0\">" + Card(L"&#xE713;", Str(L"bsAll"), L"", Btn(L"BsAll", Str(L"setupMoreBtn"))) + L"</Grid>";
            // (What can't be taken back easily: last, SETTINGS-DESIGN.md.)
            if (multi)
                x += Card(L"&#xE74D;", Str(L"removeAll"), Fill(Str(L"removeAllDesc"), L"{n}", std::to_wstring(tabs.Size())), Btn(p + L"Remove", Str(L"removeAllButton")));
            else
                x += Card(L"&#xE74D;", Str(L"remove"), Str(folder ? L"removeDescFolder" : L"removeDesc"), Btn(p + L"Remove", Str(L"removeButton")));
            return x;
        }

        // ------------------------------------------------------------ the widget gallery
        bool HasKind(const std::wstring& kind)
        {
            for (auto const& k : kWKinds)
                if (kind == k.kind) return true;
            return false;
        }

        // A widget in the gallery: its picture, name and what it shows; Add, and
        // the sidebar beside it.
        std::wstring GalleryTile(const WKind& k)
        {
            std::wstring kind = k.kind, name = Str(k.name);
            // (The picture as in Home's tiles: the widget itself, drawn by the desktop with sample
            // data over a photograph, tools/art/gallery.py; its clip plays while pointed at.)
            std::wstring pic = L"w_" + kind;
            return L"<Border Style=\"{StaticResource DbxCardStyle}\" Padding=\"0\">"
                   L"<StackPanel>"
                   L"<Grid x:Name=\"GalPic_" + kind + L"\" Background=\"Transparent\"><Viewbox><Grid Width=\"448\" Height=\"252\">" +
                   Pic(pic, L"", L"14,14,0,0", pic.c_str(), pic) + L"</Grid></Viewbox></Grid>"
                   L"<StackPanel Spacing=\"6\" Margin=\"12,10,12,12\">"
                   L"<TextBlock Text=\"" + name + L"\" Style=\"{StaticResource BodyStrongTextBlockStyle}\" TextTrimming=\"CharacterEllipsis\"/>"
                   L"<TextBlock Text=\"" + Str(k.desc) + L"\" Style=\"{StaticResource DbxCaptionTextStyle}\" TextWrapping=\"Wrap\" MaxLines=\"2\" MinHeight=\"34\"/>"
                   L"<Grid ColumnSpacing=\"6\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                   L"<Button x:Name=\"GalAdd_" + kind + L"\" HorizontalAlignment=\"Stretch\" AutomationProperties.Name=\"" + Str(L"galAdd") + L": " + name + L"\">"
                   L"<StackPanel Orientation=\"Horizontal\" Spacing=\"6\"><FontIcon Glyph=\"&#xE710;\" FontSize=\"12\"/><TextBlock Text=\"" + Str(L"galAdd") + L"\"/></StackPanel></Button>"
                   L"<Button x:Name=\"GalSide_" + kind + L"\" Grid.Column=\"1\" ToolTipService.ToolTip=\"" + Str(L"galToSide") + L"\" AutomationProperties.Name=\"" + Str(L"galToSide") + L": " + name + L"\">"
                   L"<FontIcon Glyph=\"&#xE8A0;\" FontSize=\"14\"/></Button></Grid>"
                   L"</StackPanel></StackPanel></Border>";
        }

        // The gallery's categories, each with its widgets (a kind not there yet is left out).
        struct GalleryCat { const wchar_t* title; const wchar_t* kinds[4]; };
        const GalleryCat kGalleryCats[] = {
            { L"galCatTime", { L"clock", L"calendar", L"weather" } },
            { L"galCatNotes", { L"notes", L"todo", L"clipboard" } },
            { L"galCatSystem", { L"system", L"controls", L"bluetooth", L"screentime" } },
            { L"galCatDev", { L"stocks", L"ai", L"github" } },
            { L"galCatMedia", { L"photos", L"media", nullptr } },
        };

        std::wstring GalleryTiles(int perRow)
        {
            std::wstring x;
            for (auto const& c : kGalleryCats)
            {
                std::vector<std::wstring> tiles;
                for (auto k : c.kinds)
                    if (k && HasKind(k)) tiles.push_back(GalleryTile(WKindOf(k)));
                if (tiles.empty()) continue;
                x += Section(Str(c.title)) + TileGrid(tiles, perRow, 180);
            }
            return x;
        }

        std::wstring PageGallery()
        {
            auto wd = g.data.GetNamedObject(L"widgets", JsonObject());
            auto sb = wd.GetNamedObject(L"sidebar", JsonObject());
            std::wstring x = GalleryTiles(3);
            x += Section(Str(L"galMore"));
            x += Card(L"&#xE8A0;", Str(L"pageSidebar"), Str(L"galSidebarDesc"), Toggle(L"GalSidebar", sb.GetNamedBoolean(L"on", false)));
            uint32_t have = wd.GetNamedArray(L"list", JsonArray()).Size();
            x += Card(L"&#xE713;", Str(L"galYours"), Fill(Str(L"galYoursDesc"), L"{n}", std::to_wstring(have)), Btn(L"GalManage", Str(L"galManage")), L"GalYoursN");
            return x;
        }

        std::wstring PageWelcome();
        struct Page { const wchar_t* tag; const wchar_t* title; const wchar_t* glyph; std::wstring (*build)(); const wchar_t* group; bool feature; const wchar_t* hero; const wchar_t* pic; };
        const Page kPages[] = {
            { L"home", L"pageHome", L"&#xE80F;", PageHome, nullptr, false, nullptr, nullptr },
            { L"general", L"pageGeneral", L"&#xE713;", PageGeneral, nullptr, false, nullptr, nullptr },
            { L"widgetsettings", L"faceWidget", L"&#xE713;", PageWidgetFace, nullptr, false, nullptr, nullptr },
            { L"boxsettings", L"faceBox", L"&#xE713;", PageBoxFace, nullptr, false, nullptr, nullptr },
            { L"gallery", L"faceGallery", L"&#xECA5;", PageGallery, nullptr, false, nullptr, nullptr },
            { L"updates", L"updates", L"&#xE895;", PageUpdates, nullptr, false, nullptr, nullptr },
            { L"boxes", L"pageBoxes", L"&#xE8A9;", PageBoxes, L"desktop", false, L"boxesDesc", L"boxes" },
            { L"widgets", L"pageWidgets", L"&#xECA5;", PageWidgets, L"desktop", false, L"heroWidgets", L"widgets" },
            { L"sidebar", L"pageSidebar", L"&#xE8A0;", PageSidebar, L"desktop", false, L"heroSidebar", nullptr },
            { L"tabs", L"pageTabs", L"&#xE8F1;", PageTabs, L"desktop", true, L"heroTabs", L"tabs" },
            { L"rollup", L"pageRollup", L"&#xE70E;", PageRollup, L"desktop", true, L"heroRollup", L"rollup" },
            { L"rules", L"pageRules", L"&#xE8CB;", PageRules, L"rules", true, L"rulesIntro", L"rules" },
            { L"az", L"pageAz", L"&#xE8D2;", PageAz, L"desktop", true, L"heroAz", L"az" },
            { L"folder", L"pageFolder", L"&#xE8B7;", PageFolder, L"desktop", true, L"heroFolder", L"folder" },
            { L"locks", L"pageLocks", L"&#xE72E;", PageLocks, L"desktop", true, L"heroLocks", L"locks" },
            { L"pages", L"pagePages", L"&#xE7C4;", PagePages, L"desktop", true, L"heroPages", L"pages" },
            { L"above", L"pageAbove", L"&#xE8A0;", PageAbove, L"desktop", true, L"heroAbove", L"above" },
            { L"hide", L"pageHide", L"&#xE91B;", PageHide, L"desktop", true, L"heroHide", L"hide" },
            { L"peek", L"peek", L"&#xE8FF;", PagePeek, L"desktop", true, L"heroPeek", L"peek" },
            { L"saved", L"pageSaved", L"&#xE81C;", PageSaved, L"saved", true, L"heroSaved", L"saved" },
            { L"search", L"pageSearch", L"&#xE721;", PageSearch, L"desktop", true, L"heroSearch", L"search" },
            { L"privacy", L"pagePrivacy", L"&#xED1A;", PagePrivacy, L"desktop", true, L"heroPrivacy", L"privacy" },
            { L"style", L"pageStyle", L"&#xE771;", PageStyle, L"look", false, L"heroStyle", nullptr },
            { L"look", L"pageStyles", L"&#xE737;", PageLook, L"look", false, L"heroLook", nullptr },
            { L"icons", L"pageIcons", L"&#xE8B9;", PageIcons, L"look", false, L"iconsDesc", nullptr },
            { L"blend", L"pageBlend", L"&#xE81E;", PageBlend, L"look", true, L"heroBlend", nullptr },
            { L"select", L"pageSelect", L"&#xE8B3;", PageSelect, L"look", false, nullptr, nullptr },
            { L"menus", L"pageMenus", L"&#xE700;", PageMenus, L"look", false, nullptr, nullptr },
            { L"window", L"pageWindow", L"&#xE737;", PageWindow, L"look", false, nullptr, nullptr },
            { L"touches", L"pageTouches", L"&#xE945;", PageTouches, L"look", false, nullptr, nullptr },
            { L"welcome", L"pageSetup", L"&#xF133;", PageWelcome, nullptr, false, nullptr, nullptr },
            { L"bug", L"pageBug", L"&#xEBE8;", PageBug, nullptr, false, L"bugIntro", nullptr },
            { L"about", L"pageAbout", L"&#xE946;", PageAbout, nullptr, false, L"aboutIntro", nullptr },
        };

        // The navigation's groups (PowerToys' categories): their own colorful icons; the pages in
        // them have theirs, the pages outside a plain glyph.
        struct NavGroup { const wchar_t* id; const wchar_t* title; const wchar_t* icon; };
        const NavGroup kGroups[] = {
            { L"organize", L"navOrganize", L"organize" },
            { L"desktop", L"navDesktop", L"desktop" },
            { L"look", L"pageLook", L"lookgroup" },
        };

        // A page's top: a picture of the feature on a desktop, and what it does beside it.
        std::wstring Hero(const Page* p)
        {
            // (No picture: a feature's page still has its icon beside what it does, as under one.)
            // Keep the example for an empty list. Once there are items, put their settings in view.
            auto tag = std::wstring_view(p->tag);
            bool hasItems = (tag == L"boxes" && g.data.GetNamedArray(L"boxes", JsonArray()).Size()) ||
                            (tag == L"widgets" && g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedArray(L"list", JsonArray()).Size());
            if ((!p->pic || hasItems) && p->group)
                return L"<Grid ColumnSpacing=\"16\" Margin=\"0,0,0,20\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>" +
                       SettingsIcon(p->tag, 32, L"Top") +
                       L"<TextBlock Grid.Column=\"1\" Text=\"" + Str(p->hero) + L"\" TextWrapping=\"Wrap\" Style=\"{StaticResource BodyTextBlockStyle}\"/></Grid>";
            if (!p->pic)
                return L"<TextBlock Text=\"" + Str(p->hero) + L"\" Style=\"{StaticResource DbxNoteTextStyle}\" Margin=\"1,0,0,16\"/>";
            // The picture as wide as the page (its clip playing; see WireClip), scaled down with
            // the window, and what the feature does under it.
            return L"<StackPanel Spacing=\"12\" Margin=\"0,0,0,20\"><Viewbox StretchDirection=\"DownOnly\" HorizontalAlignment=\"Left\" MaxWidth=\"1000\">" +
                   Pic(p->pic, L"Width=\"1000\" Height=\"562.5\"", L"8", p->pic, L"hero") +
                   L"</Viewbox><Grid ColumnSpacing=\"16\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>" +
                   SettingsIcon(p->tag, 32, L"Top") +
                   L"<TextBlock Grid.Column=\"1\" Text=\"" + Str(p->hero) + L"\" TextWrapping=\"Wrap\" Style=\"{StaticResource BodyTextBlockStyle}\"/></Grid></StackPanel>";
        }

        const Page* CurrentPage()
        {
            const Page* cur = &kPages[0];
            for (auto const& p : kPages)
                if (g.page == p.tag) cur = &p;
            return cur;
        }

        std::wstring CanonPage(const std::wstring& tag)
        {
            if (tag == L"searchlook") return L"search";
            if (tag == L"sidelook") return L"sidebar";
            if (tag == L"widgetlook") return L"widgets";
            return tag;
        }

        const Page* PageByTag(const std::wstring& tag)
        {
            for (auto const& p : kPages)
                if (tag == p.tag) return &p;
            return nullptr;
        }

        // A single, staged form. The only required choice is what happens to loose icons.
        struct SetupChoice { const wchar_t* id; const wchar_t* title; const wchar_t* desc; };
        constexpr SetupChoice kLayouts[] = {
            { L"organize", L"setupOrganize", L"setupOrganizeDesc" },
            { L"empty", L"setupEmpty", L"setupEmptyDesc" },
            { L"keep", L"setupKeep", L"setupKeepDesc" },
        };
        constexpr const wchar_t* kStarters[] = { L"clock", L"calendar", L"notes", L"todo" };

        std::wstring PageWelcome()
        {
            std::wstring x = L"<StackPanel Spacing=\"4\" AutomationProperties.Name=\"" + Str(L"setupTitle") + L"\">";
            for (auto c : kLayouts)
            {
                auto title = Str(c.title), desc = Str(c.desc);
                x += L"<Border Style=\"{StaticResource DbxCardStyle}\" Padding=\"16,8\"><RadioButton x:Name=\"Start_" + std::wstring(c.id) + L"\" GroupName=\"LayoutChoice\" HorizontalAlignment=\"Stretch\" HorizontalContentAlignment=\"Stretch\""
                     L" Padding=\"12,0,0,0\" AutomationProperties.Name=\"" + title +
                     L"\" AutomationProperties.HelpText=\"" + desc + L"\"" + (g.setup.layout == c.id ? L" IsChecked=\"True\"" : L"") +
                     L"><StackPanel Spacing=\"2\"><TextBlock Text=\"" + title + L"\" TextWrapping=\"Wrap\" Style=\"{StaticResource BodyStrongTextBlockStyle}\"/>" +
                     Caption(desc, L"0") + L"</StackPanel></RadioButton></Border>";
            }
            x += L"</StackPanel>";
            auto look = g.data.GetNamedObject(L"look", JsonObject());
            std::vector<std::wstring> tiles;
            for (auto const& v : look.GetNamedArray(L"presets", JsonArray()))
                tiles.push_back(PresetPreview(v.GetObject()));
            x += Section(Str(L"setupLookTitle")) + TileGrid(tiles, 3, 125);
            x += Section(Str(L"setupWidgetsTitle"));
            tiles.clear();
            for (auto id : kStarters)
                if (HasKind(id))
                {
                    auto const& k = WKindOf(id);
                    tiles.push_back(L"<CheckBox x:Name=\"Add_" + std::wstring(id) + L"\" Content=\"" + Str(k.name) +
                                    L"\" HorizontalAlignment=\"Stretch\"" + (g.setup.widgets.count(id) ? L" IsChecked=\"True\"" : L"") + L"/>");
                }
            return x + TileGrid(tiles, 4, 145) + Caption(Str(L"setupWidgetsDesc"));
        }

        // A page: its title, fixed at the top as in Windows Settings, over its cards in a
        // scroller. `standalone`: a XAML document of its own (a page switch puts it into the
        // navigation view that is there). `animate`: the cards start hidden and SwitchPage brings
        // them in as Windows Settings does (the title changes at once; the cards rise into place).
        // (One animation for the whole page: per-card entrance transitions started late, after the
        // page had already been drawn once, so it blinked and the pictures popped.)
        // A page's markup coming in: its cards invisible at first, to fade in (see Rise).
        std::wstring Animated(std::wstring x)
        {
            size_t at = x.find(L"x:Name=\"PageBody\"");
            size_t gt = at == std::wstring::npos ? at : x.find(L'>', at);
            if (gt == std::wstring::npos) return x;
            x.insert(gt + 1, L"<StackPanel.OpacityTransition><ScalarTransition Duration=\"0:0:0.083\"/></StackPanel.OpacityTransition>");
            x.insert(gt, L" Opacity=\"0\"");
            return x;
        }

        std::wstring PageXaml(const Page* cur, bool animate)
        {
            std::wstring x = L"<Grid";
            x += L" xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" xmlns:x=\"http://schemas.microsoft.com/winfx/2006/xaml\"";
            bool welcome = std::wstring_view(cur->tag) == L"welcome";
            x += L"><Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"*\"/>";
            if (welcome) x += L"<RowDefinition Height=\"Auto\"/>";
            x += L"</Grid.RowDefinitions>";
            // The editor title identifies the item being changed.
            std::wstring heading = Str(cur->title);
            if (std::wstring_view(cur->tag) == L"boxsettings")
            {
                if (auto o = FaceBoxData()) heading = Esc(o.GetNamedString(L"title", L"").c_str());
            }
            else if (std::wstring_view(cur->tag) == L"widgetsettings")
            {
                if (auto o = FaceWidgetData()) heading = WidgetName(o);
            }
            else if (std::wstring_view(cur->tag) == L"gallery")
                heading = Str(L"galTitle");
            std::wstring footer;
            if (welcome)
            {
                heading = Str(L"setupTitle");
                footer = L"<Grid Grid.Row=\"2\" ColumnSpacing=\"16\" Padding=\"36,16\" BorderThickness=\"0,1,0,0\" BorderBrush=\"{ThemeResource DividerStrokeColorDefaultBrush}\">"
                     L"<Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                     L"<TextBlock Text=\"" + Str(L"setupStartDesc") + L"\" VerticalAlignment=\"Center\" TextWrapping=\"Wrap\" Style=\"{StaticResource DbxCaptionTextStyle}\"/>"
                     L"<Grid Grid.Column=\"1\">" + Btn(L"SetupApply", Str(L"setupApply"), !g.setup.layout.empty(), true) + L"</Grid></Grid>";
            }
            x += L"<TextBlock x:Name=\"PageTitle\" Text=\"" + heading + L"\" Style=\"{StaticResource TitleTextBlockStyle}\" AutomationProperties.HeadingLevel=\"Level1\" Margin=\"36,12,36,16\" MaxWidth=\"1000\" HorizontalAlignment=\"Stretch\" TextTrimming=\"CharacterEllipsis\"/>";
            x += L"<ScrollViewer x:Name=\"Scroll\" Grid.Row=\"1\" VerticalScrollBarVisibility=\"Auto\" ZoomMode=\"Disabled\">";
            // In a Grid: straight in the ScrollViewer, a page narrower than MaxWidth was placed by
            // its own width and then stretched, so it sat off to the right in a wide window.
            // (PageMove inside a plain Grid: the scroller moves its content's composition visual, and
            // Rise moves PageMove's; one element's visual for both crashed the window. Transparent,
            // not empty: the gaps between cards catch the wheel too.)
            x += L"<Grid Background=\"Transparent\"><Grid x:Name=\"PageMove\"><StackPanel x:Name=\"PageBody\" Spacing=\"4\" Margin=\"36,0,36,36\" MaxWidth=\"1000\">";
            if (cur->hero) x += Hero(cur);
            x += cur->build();
            x += L"</StackPanel></Grid></Grid></ScrollViewer>" + footer + L"</Grid>";
            return animate ? Animated(std::move(x)) : x;
        }

        // A face: its name on the title bar, the page under it, no navigation (see IsFace).
        // A face's title: which widget or box it is for first (several can be open).
        std::wstring FaceTitle(const Page* cur)
        {
            std::wstring of;
            if (std::wstring(cur->tag) == L"widgetsettings") { if (auto w = FaceWidgetData()) of = WidgetName(w); }
            else if (std::wstring(cur->tag) == L"boxsettings") { if (auto b = FaceBoxData()) of = Esc(b.GetNamedString(L"title", L"").c_str()); }
            return of.empty() ? Str(cur->title) : of + L" – " + Str(cur->title);
        }

        // The Undo bar over the bottom of a window (ShowUndoBar): the desktop's (undobar.rs) in the
        // window's own colors (PaintUndoBar). What happened, Undo at its right end, and along its
        // bottom the time left.
        std::wstring UndoBarXaml()
        {
            return L"<Grid x:Name=\"UndoBar\" Grid.Row=\"1\" Visibility=\"Collapsed\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Bottom\" Margin=\"24,0,24,24\" Height=\"48\" MinWidth=\"260\" CornerRadius=\"8\" Translation=\"0,0,40\">"
                   L"<Grid.RenderTransform><TranslateTransform/></Grid.RenderTransform><Grid.Shadow><ThemeShadow/></Grid.Shadow>"
                   L"<Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                   L"<FontIcon x:Name=\"UndoBarIcon\" FontSize=\"16\" Margin=\"16,0,12,0\" VerticalAlignment=\"Center\"/>"
                   L"<TextBlock x:Name=\"UndoBarText\" Grid.Column=\"1\" VerticalAlignment=\"Center\" TextTrimming=\"CharacterEllipsis\" Margin=\"0,0,24,0\" AutomationProperties.LiveSetting=\"Polite\"/>"
                   L"<Button x:Name=\"UndoBarBtn\" Grid.Column=\"2\" Content=\"" + Str(L"undoButton") + L"\" Height=\"32\" MinWidth=\"64\" Padding=\"12,0\" Margin=\"0,0,8,0\" VerticalAlignment=\"Center\"/>"
                   L"<Border x:Name=\"UndoBarTrack\" Grid.ColumnSpan=\"3\" Height=\"3\" VerticalAlignment=\"Bottom\"/>"
                   L"<Border x:Name=\"UndoBarLine\" Grid.ColumnSpan=\"3\" Height=\"3\" VerticalAlignment=\"Bottom\"><Border.RenderTransform><ScaleTransform/></Border.RenderTransform></Border>"
                   L"<Border x:Name=\"UndoBarEdge\" Grid.ColumnSpan=\"3\" CornerRadius=\"8\" BorderThickness=\"1\" IsHitTestVisible=\"False\"/></Grid>";
        }

        std::wstring FaceXaml(const Page* cur, const std::wstring& page)
        {
            return LR"(<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">
<Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="*"/></Grid.RowDefinitions>
<Grid x:Name="TitleBar" Height="48" Background="Transparent"><StackPanel Orientation="Horizontal" Spacing="12" Margin="16,0,16,0" VerticalAlignment="Center">
<Image Source="ms-appx:///deskboxes-small.png" Width="16" Height="16"/><TextBlock Text=")" + FaceTitle(cur) + LR"(" Style="{StaticResource CaptionTextBlockStyle}" TextTrimming="CharacterEllipsis" VerticalAlignment="Center"/></StackPanel></Grid>
<NavigationView x:Name="Nav" Grid.Row="1" PaneDisplayMode="LeftMinimal" IsPaneVisible="False" IsBackButtonVisible="Collapsed" IsSettingsVisible="False" IsPaneToggleButtonVisible="False" IsTitleBarAutoPaddingEnabled="False">)" +
                   page + L"</NavigationView>" + UndoBarXaml() + L"</Grid>";
        }

        std::wstring BuildXaml(const std::wstring& page)
        {
            const Page* cur = CurrentPage();
            if (IsFace(cur->tag)) return FaceXaml(cur, page);
            // A build not published on GitHub says so beside the title (update.rs `beta`).
            std::wstring beta;
            if (g.data.GetNamedObject(L"app", JsonObject()).GetNamedBoolean(L"beta", false))
                beta = L"<Border Background=\"{ThemeResource SystemFillColorCautionBackgroundBrush}\" BorderBrush=\"{ThemeResource SystemFillColorCautionBrush}\" BorderThickness=\"1\" CornerRadius=\"4\" Padding=\"6,1,6,2\" VerticalAlignment=\"Center\">"
                       L"<TextBlock Text=\"BETA\" Foreground=\"{ThemeResource TextFillColorPrimaryBrush}\" FontSize=\"11\" FontWeight=\"SemiBold\"/></Border>";
            std::wstring x = LR"(<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">
<Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="*"/></Grid.RowDefinitions>
<Grid x:Name="TitleBar" Height="48" Background="Transparent"><Grid.ColumnDefinitions><ColumnDefinition Width="Auto"/><ColumnDefinition Width="*"/><ColumnDefinition Width="150"/></Grid.ColumnDefinitions>
<StackPanel Orientation="Horizontal" Spacing="12" Margin="16,0,16,0" VerticalAlignment="Center">
<Image Source="ms-appx:///deskboxes-small.png" Width="16" Height="16"/><TextBlock Text=")" + Str(L"title") + LR"(" Style="{StaticResource CaptionTextBlockStyle}" VerticalAlignment="Center"/>)" + beta + LR"(</StackPanel>
<AutoSuggestBox x:Name="Find" Grid.Column="1" MaxWidth="520" HorizontalAlignment="Stretch" VerticalAlignment="Center" PlaceholderText=")" + Str(L"findPlaceholder") + LR"(" QueryIcon="Find" AutomationProperties.Name=")" + Str(L"findPlaceholder") + LR"("/></Grid>
<NavigationView x:Name="Nav" Grid.Row="1" PaneDisplayMode="Auto" CompactModeThresholdWidth="0" ExpandedModeThresholdWidth="1007" IsBackButtonVisible="Collapsed" IsSettingsVisible="False" IsPaneToggleButtonVisible="True" OpenPaneLength="288" IsTitleBarAutoPaddingEnabled="False">
<NavigationView.MenuItems>)";
            // A group's or a grouped page's colorful icon; a page outside the groups has a glyph.
            auto icon = [](const std::wstring& name)
            {
                return L"<ImageIcon><ImageIcon.Source>" + SettingsIconSource(name, 20) + L"</ImageIcon.Source></ImageIcon>";
            };
            auto item = [cur, icon](const Page& p)
            {
                return L"<NavigationViewItem Tag=\"" + std::wstring(p.tag) + L"\" Content=\"" + Str(p.title) + L"\"" + Sel(&p == cur) +
                       L"><NavigationViewItem.Icon>" + (p.group ? icon(p.tag) : L"<FontIcon Glyph=\"" + std::wstring(p.glyph) + L"\"/>") +
                       L"</NavigationViewItem.Icon></NavigationViewItem>";
            };
            auto group = [&](const wchar_t* id)
            {
                for (auto const& gr : kGroups)
                {
                    if (std::wstring_view(gr.id) != id) continue;
                    bool open = (cur->group && std::wstring_view(cur->group) == gr.id) || g.openGroups.count(gr.id);
                    x += L"<NavigationViewItem x:Name=\"Grp_" + std::wstring(gr.id) + L"\" Tag=\"\" Content=\"" + Str(gr.title) + L"\" SelectsOnInvoked=\"False\"" +
                         std::wstring(open ? L" IsExpanded=\"True\"" : L"") +
                         L"><NavigationViewItem.Icon>" + icon(gr.icon) + L"</NavigationViewItem.Icon><NavigationViewItem.MenuItems>";
                    for (auto const& c : kPages)
                    {
                        if (!c.group || std::wstring_view(c.group) != gr.id) continue;
                        x += item(c);
                    }
                    // Put the shortcut last. Align its noninteractive link glyph with the group chevrons.
                    if (std::wstring_view(gr.id) == L"look")
                    {
                        x += L"<NavigationViewItem Tag=\"searchlook\" SelectsOnInvoked=\"False\" HorizontalContentAlignment=\"Stretch\" AutomationProperties.Name=\"" + Str(L"pageSearch") +
                             L"\" ToolTipService.ToolTip=\"" + Str(L"searchLookLink") + L"\" AutomationProperties.HelpText=\"" + Str(L"searchLookLink") +
                             L"\"><NavigationViewItem.Icon>" + icon(L"search") + L"</NavigationViewItem.Icon>"
                             L"<Grid IsHitTestVisible=\"False\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                             L"<TextBlock Text=\"" + Str(L"pageSearch") + L"\" TextTrimming=\"CharacterEllipsis\"/>"
                             L"<FontIcon Grid.Column=\"1\" Margin=\"0,0,-8,0\" Glyph=\"&#xE8A7;\" FontSize=\"12\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/>"
                             L"</Grid></NavigationViewItem>";
                    }
                    x += L"</NavigationViewItem.MenuItems></NavigationViewItem>";
                }
            };
            auto top = [&](const wchar_t* tag) { if (auto p = PageByTag(tag)) x += item(*p); };
            top(L"home");
            x += L"<NavigationViewItemSeparator/>";
            group(L"desktop");
            group(L"look");
            top(L"rules");
            top(L"saved");
            top(L"general");
            x += L"</NavigationView.MenuItems><NavigationView.FooterMenuItems><NavigationViewItemSeparator/>";
            top(L"updates");
            top(L"bug");
            top(L"about");
            x += L"</NavigationView.FooterMenuItems>" + page + L"</NavigationView>";
            return x + UndoBarXaml() + L"</Grid>";
        }

        // ------------------------------------------------------------ sending
        // A setting that keeps changing (a slider dragged, a switch flicked again and again) is
        // sent at once, then at most once every kSendGapMs, and its last value always: the
        // desktop is drawn again for each, and a value per slider step made dragging heavy on
        // slow PCs. Anything else sent first sends what waits, so the core gets all in order.
        constexpr double kSendGapMs = 90;
        struct Waiting { std::wstring key; JsonObject msg{ nullptr }; };
        std::vector<Waiting> g_waiting;           // in the order they came
        std::map<std::wstring, double> g_sentAt;  // when each setting was last sent
        winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer g_sendTimer{ nullptr };

        void SendNow(const std::wstring& k, JsonObject const& o)
        {
            g_sentAt[k] = NowMs();
            if (Timing()) Log(L"settings timing: sent %s", k.c_str());
            // (Either window's: the same pipe.)
            if (g.send) return g.send(o);
            for (auto const& s : g_states)
                if (s->send) return s->send(o);
        }

        void FlushWaiting()
        {
            if (g_sendTimer) g_sendTimer.Stop();
            auto w = std::move(g_waiting);
            g_waiting.clear();
            for (auto& x : w) SendNow(x.key, x.msg);
        }

        // A value sent is one of many in a row (a color picker's ring being dragged): the core
        // tells the window what else it changes once they pause, not per value (as for numbers).
        bool g_liveSend = false;

        void Send(const wchar_t* scope, double id, const wchar_t* key, IJsonValue const& value, bool coalesce = true)
        {
            if (g.wiring || !g.send) return;
            JsonObject o;
            o.SetNamedValue(L"scope", JsonValue::CreateStringValue(scope));
            o.SetNamedValue(L"box", JsonValue::CreateNumberValue(id));
            o.SetNamedValue(L"key", JsonValue::CreateStringValue(key));
            std::wstring_view field = key;
            if ((field == L"clear" || field == L"defaultClear" || field == L"look.clear") && value.ValueType() == JsonValueType::Number && value.GetNumber() == kAutomaticMica / 100.0)
                o.SetNamedValue(L"value", JsonValue::CreateNullValue()); // Mica's Auto stop; never persist it as 0%.
            else o.SetNamedValue(L"value", value);
            if (g_liveSend) o.SetNamedValue(L"live", JsonValue::CreateBooleanValue(true));
            std::wstring k = std::wstring(scope) + L"|" + Num(id) + L"|" + key;
            // Bind queued edits to the box shown when the control changed.
            if (id && (std::wstring(scope) == L"box" || std::wstring(scope) == L"cmd"))
            {
                double tab = 0;
                if (std::wstring(key) == L"dbx.boxsettings" && value.ValueType() == JsonValueType::Number)
                    tab = value.GetNumber();
                else if (g.page == L"boxsettings" && id == g.faceBox)
                    if (auto box = FaceBoxData()) tab = box.GetNamedNumber(L"tabId", 0);
                if (tab)
                {
                    o.SetNamedValue(L"tabId", JsonValue::CreateNumberValue(tab));
                    k += L"|" + Num(tab);
                }
            }
            if (coalesce)
            {
                double now = NowMs();
                for (auto& w : g_waiting)
                    if (w.key == k) { w.msg = o; return; }
                auto last = g_sentAt.find(k);
                if (g.window && last != g_sentAt.end() && now - last->second < kSendGapMs)
                {
                    g_waiting.push_back({ k, o });
                    if (!g_sendTimer)
                    {
                        g_sendTimer = g.window.DispatcherQueue().CreateTimer();
                        g_sendTimer.IsRepeating(false);
                        g_sendTimer.Tick(Here([](auto&&, auto&&) { Guarded(L"sending", [] { FlushWaiting(); }); }));
                    }
                    if (!g_sendTimer.IsRunning())
                    {
                        g_sendTimer.Interval(std::chrono::milliseconds((long long)std::max(10.0, kSendGapMs - (now - last->second))));
                        g_sendTimer.Start();
                    }
                    return;
                }
            }
            FlushWaiting();
            SendNow(k, o);
        }

        // Whether it left the page that is shown (see Forget).
        bool Gone(winrt::Windows::Foundation::IInspectable const& o)
        {
            if (!o || g.gone.empty()) return false;
            for (auto const& w : g.gone)
                if (auto e = w.get(); e && e == o) return true;
            return false;
        }

        // A named element by walking the tree: for cards moved in from another XAML document
        // (Refresh), whose names their new page's FindName does not know.
        mux::DependencyObject FindNamed(mux::DependencyObject const& o, const std::wstring& name)
        {
            if (auto fe = o.try_as<mux::FrameworkElement>(); fe && fe.Name() == name && !Gone(fe)) return o;
            int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
            for (int i = 0; i < n; i++)
                if (auto r = FindNamed(mux::Media::VisualTreeHelper::GetChild(o, i), name)) return r;
            return nullptr;
        }

        // A named element in the cards of an opened group (see FillGroup).
        winrt::Windows::Foundation::IInspectable FindLazy(const std::wstring& name)
        {
            for (auto const& w : g.lazyRoots)
                if (auto r = w.get())
                    if (winrt::unbox_value_or<winrt::hstring>(r.Tag(), L"") != L"stale")
                        if (auto o = r.FindName(name); o && !Gone(o)) return o;
            return nullptr;
        }

        template <class T> T Find(mux::FrameworkElement const& root, const std::wstring& name)
        {
            auto o = root.FindName(name);
            if (Gone(o)) o = nullptr;
            if (!o) o = FindLazy(name);
            if (!o && g.moved) o = FindNamed(root, name);
            return o ? o.try_as<T>() : T{ nullptr };
        }

        // ------------------------------------------------------------ smooth scrolling
        // Motion and effects › Smooth scrolling, in this window too: a wheel notch glides to its
        // place in every list that scrolls (a drop-down's list jumped a row at a time). The
        // wheel is taken at the list's content, before its ScrollViewer, and the view is moved
        // with ChangeView's animation toward a target that further notches push on.
        bool SmoothOn() { return g.data && g.data.GetNamedObject(L"extras", JsonObject()).GetNamedBoolean(L"smoothScroll", true); }
        // Scroll viewers and drop-downs given it (weak: an address can come back for another).
        std::vector<winrt::weak_ref<mux::DependencyObject>> g_smoothed;
        bool FirstSmooth(mux::DependencyObject const& o)
        {
            std::erase_if(g_smoothed, [](auto const& w) { return !w.get(); });
            for (auto const& w : g_smoothed)
                if (w.get() == o) return false;
            g_smoothed.push_back(winrt::make_weak(o));
            return true;
        }
        void SmoothWheel(muxc::ScrollViewer const& sv)
        {
            auto content = sv.Content().try_as<mux::UIElement>();
            if (!content || !FirstSmooth(sv)) return;
            struct Glide { double target = -1; };
            auto st = std::make_shared<Glide>();
            content.AddHandler(mux::UIElement::PointerWheelChangedEvent(), winrt::box_value(mux::Input::PointerEventHandler(
                [st, weak = winrt::make_weak(sv)](auto&&, mux::Input::PointerRoutedEventArgs const& e)
                {
                    auto sv = weak.get();
                    if (!sv || e.Handled() || !SmoothOn()) return;
                    auto pt = e.GetCurrentPoint(sv);
                    auto pr = pt.Properties();
                    // (Sideways wheels, Ctrl+wheel zoom and touchpads' own scrolling: as they are.)
                    if (pr.IsHorizontalMouseWheel() || (e.KeyModifiers() & winrt::Windows::System::VirtualKeyModifiers::Control) != winrt::Windows::System::VirtualKeyModifiers::None) return;
                    double max = sv.ScrollableHeight();
                    if (max <= 0) return;
                    int delta = pr.MouseWheelDelta();
                    double now = sv.VerticalOffset();
                    // A new glide starts from where the view is; one under way goes on from its target.
                    double from = st->target >= 0 && std::abs(st->target - now) > 1 ? st->target : now;
                    // Windows' "lines to scroll at a time" (3), a list row's height each (the native
                    // lists' 3 rows a notch); "a screen at a time" is most of the list.
                    UINT lines = 3;
                    SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &lines, 0);
                    double step = lines == WHEEL_PAGESCROLL ? sv.ViewportHeight() * 0.9 : std::min(sv.ViewportHeight() * 0.8, std::max(1u, lines) * 32.0);
                    double to = std::clamp(from - delta / 120.0 * step, 0.0, max);
                    e.Handled(true);
                    if (std::abs(to - now) < 0.5) { st->target = -1; return; }
                    st->target = to;
                    sv.ChangeView(nullptr, to, nullptr, false);
                })), true);
        }
        // A newly opened list can inherit a wait or resize cursor until the first
        // mouse move. Only change the cursor over this window's own popup.
        void RestoreListCursor()
        {
            POINT pt{};
            if (!g.hwnd || !GetCursorPos(&pt)) return;
            HWND popup = WindowFromPoint(pt);
            if (!popup || GetWindowThreadProcessId(popup, nullptr) != GetCurrentThreadId() ||
                GetWindow(popup, GW_OWNER) != g.hwnd) return;
            POINT client = pt;
            RECT bounds{};
            if (ScreenToClient(popup, &client) && GetClientRect(popup, &bounds) && PtInRect(&bounds, client))
                SetCursor(LoadCursorW(nullptr, IDC_ARROW));
        }

        // The pages scroll as WinUI scrolls them (smoothly already); a dropdown's list did not:
        // its wheel glides (`inList`: inside an open dropdown).
        void SmoothAll(mux::DependencyObject const& o, bool inList = false)
        {
            if (auto sv = o.try_as<muxc::ScrollViewer>(); sv && inList) SmoothWheel(sv);
            if (auto cb = o.try_as<muxc::ComboBox>(); cb && FirstSmooth(cb))
                cb.DropDownOpened(Here([w = winrt::make_weak(cb)](auto&&, auto&&)
                {
                    // The popup can still be building its items when DropDownOpened fires.
                    if (auto combo = w.get()) combo.DispatcherQueue().TryEnqueue(Here([w]
                    {
                        auto cb = w.get();
                        if (!cb || !cb.IsDropDownOpen() || !cb.XamlRoot()) return;
                        RestoreListCursor();
                        // Walk up from the list, which lives outside the page's visual tree.
                        for (mux::DependencyObject o = cb.ItemsPanelRoot(); o; o = mux::Media::VisualTreeHelper::GetParent(o))
                            if (auto sv = o.try_as<muxc::ScrollViewer>())
                            {
                                // Avoid WinUI's single-row snap interrupting the palette's wheel glide.
                                if (cb.Name() == L"BoxPalette")
                                    sv.VerticalSnapPointsType(SmoothOn() ? muxc::SnapPointsType::None : muxc::SnapPointsType::OptionalSingle);
                                SmoothWheel(sv);
                                return;
                            }
                        for (auto const& pop : mux::Media::VisualTreeHelper::GetOpenPopupsForXamlRoot(cb.XamlRoot()))
                            if (auto child = pop.Child()) SmoothAll(child, true);
                    }));
                }));
            int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
            for (int i = 0; i < n; i++) SmoothAll(mux::Media::VisualTreeHelper::GetChild(o, i), inList);
        }
        // After the window's content changed (a page, a group's cards): once it is laid out.
        void SmoothSoon()
        {
            if (!g.window) return;
            auto t = g.window.DispatcherQueue().CreateTimer();
            t.IsRepeating(false);
            t.Interval(std::chrono::milliseconds(400));
            t.Tick(Here([t](auto&&, auto&&)
                {
                    t.Stop();
                    if (g.window)
                        if (auto root = g.window.Content()) Guarded(L"smooth scrolling", [&] { SmoothAll(root); });
                }));
            t.Start();
        }

        // Controls that leave the window (a page or a group's cards made again) can still be held by
        // something outside it: Narrator, or any other tool that uses UI Automation. A dropdown
        // opened after it left took the whole app down ("Catastrophic failure"). So what goes has
        // its lists closed, and answers to nothing any more. `swap` puts the new content in.
        void EachControl(mux::DependencyObject const& o, std::function<bool(muxc::Control const&)> const& f)
        {
            if (auto c = o.try_as<muxc::Control>(); c && !f(c)) return;
            int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
            for (int i = 0; i < n; i++) EachControl(mux::Media::VisualTreeHelper::GetChild(o, i), f);
        }
        template <class F> void Replace(winrt::Windows::Foundation::IInspectable const& old, F swap)
        {
            auto was = old.try_as<mux::DependencyObject>();
            if (was)
                EachControl(was, [](muxc::Control const& c)
                {
                    if (auto cb = c.try_as<muxc::ComboBox>(); cb && cb.IsDropDownOpen()) cb.IsDropDownOpen(false);
                    return true;
                });
            swap();
            // (What a control holds is disabled with it.)
            if (was) EachControl(was, [](muxc::Control const& c) { c.IsEnabled(false); return false; });
        }

        std::wstring Tag(muxc::ComboBox const& c, const wchar_t* fallback)
        {
            auto it = c.SelectedItem().try_as<muxc::ComboBoxItem>();
            return it ? std::wstring(winrt::unbox_value_or<winrt::hstring>(it.Tag(), fallback).c_str()) : fallback;
        }

        void OnCombo(mux::FrameworkElement const& root, const std::wstring& name, std::function<void(std::wstring)> f)
        {
            if (auto c = Find<muxc::ComboBox>(root, name))
            {
                SmoothAll(c);
                c.SelectionChanged(Here([f](auto&& sender, auto&&) { f(Tag(sender.template as<muxc::ComboBox>(), L"")); }));
            }
        }

        void OnToggle(mux::FrameworkElement const& root, const std::wstring& name, const wchar_t* scope, const wchar_t* key, double id = 0)
        {
            if (auto t = Find<muxc::ToggleSwitch>(root, name))
            {
                t.Toggled(Here([scope, key, id](auto&& sender, auto&&)
                {
                    auto t = sender.template as<muxc::ToggleSwitch>();
                    // Its "On"/"Off" text, beside it (see Toggle). (Found again each time: a weak
                    // reference to a text nothing else holds is empty by now, and the text stayed.)
                    if (auto row = t.Parent().template try_as<muxc::StackPanel>(); row && row.Children().Size() > 0)
                        if (auto state = row.Children().GetAt(0).template try_as<muxc::TextBlock>())
                            state.Text(winrt::hstring(Str(t.IsOn() ? L"toggleOn" : L"toggleOff")));
                    Send(scope, id, key, JsonValue::CreateBooleanValue(t.IsOn()));
                }));
            }
        }

        // ------------------------------------------------------------ Updates › Get beta versions
        // Turned on: a warning first (a beta will crash, the ping that comes with it, where to
        // report bugs, how to leave), its button usable only after 3 seconds. Off: at once.
        bool g_betaQuiet = false;  // (the switch set from here, not by the user)

        void SetBetaSwitch(muxc::ToggleSwitch const& t, bool on)
        {
            g_betaQuiet = true;
            t.IsOn(on);
            g_betaQuiet = false;
            // Its "On"/"Off" text, beside it (see Toggle).
            if (auto row = t.Parent().try_as<muxc::StackPanel>(); row && row.Children().Size() > 0)
                if (auto state = row.Children().GetAt(0).try_as<muxc::TextBlock>())
                    state.Text(winrt::hstring(Str(on ? L"toggleOn" : L"toggleOff")));
        }

        std::wstring BetaPara(const std::wstring& text, bool strong = false)
        {
            return L"<TextBlock TextWrapping=\"Wrap\" Text=\"" + text + L"\"" + (strong ? L" FontWeight=\"SemiBold\"" : L"") + L"/>";
        }

        void AskBeta(muxc::ToggleSwitch const& t)
        {
            SetBetaSwitch(t, false);
            muxc::ContentDialog d;
            d.XamlRoot(t.XamlRoot());
            if (auto st = mux::Application::Current().Resources().TryLookup(winrt::box_value(L"DefaultContentDialogStyle")))
                d.Style(st.as<mux::Style>());
            if (auto top = t.XamlRoot().Content().try_as<mux::FrameworkElement>()) d.RequestedTheme(top.ActualTheme());
            d.Title(winrt::box_value(winrt::hstring(Str(L"betaAskTitle"))));
            std::wstring bugs = Str(L"betaAskBugs");
            if (size_t at = bugs.find(L"{page}"); at != std::wstring::npos) bugs.replace(at, 6, Str(L"pageBug"));
            d.Content(LoadXaml(L"<StackPanel xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" Spacing=\"12\" MaxWidth=\"460\">" +
                               BetaPara(Str(L"betaAskCrash"), true) + BetaPara(Str(L"betaAskData")) +
                               L"<HyperlinkButton Padding=\"0\" Content=\"" + Str(L"betaAskPrivacy") +
                               L"\" NavigateUri=\"https://github.com/deskboxes/deskboxes/blob/main/docs/PRIVACY.md#beta-versions\"/>" +
                               BetaPara(bugs) + BetaPara(Str(L"betaAskBack")) + L"</StackPanel>"));
            d.CloseButtonText(winrt::hstring(Str(L"betaAskCancel")));
            d.DefaultButton(muxc::ContentDialogButton::Close);
            // Its button after 3 seconds, counting down on it.
            auto left = std::make_shared<int>(3);
            auto label = [left] { return winrt::hstring(Str(L"betaAskOk") + (*left > 0 ? L" (" + std::to_wstring(*left) + L")" : L"")); };
            d.PrimaryButtonText(label());
            d.IsPrimaryButtonEnabled(false);
            auto timer = d.DispatcherQueue().CreateTimer();
            timer.Interval(std::chrono::seconds(1));
            timer.IsRepeating(true);
            winrt::weak_ref<muxc::ContentDialog> wd{ d };
            timer.Tick(Here([left, label, wd](auto const& tm, auto&&)
                {
                    auto d = wd.get();
                    if (!d) { tm.Stop(); return; }
                    if (--*left <= 0) { tm.Stop(); d.IsPrimaryButtonEnabled(true); }
                    d.PrimaryButtonText(label());
                }));
            winrt::weak_ref<muxc::ToggleSwitch> wt{ t };
            d.PrimaryButtonClick([wt](auto&&, auto&&)
                {
                    if (auto t = wt.get()) SetBetaSwitch(t, true);
                    Send(L"update", 0, L"beta", JsonValue::CreateBooleanValue(true));
                });
            d.Closed(Here([timer](auto&&, auto&&) { timer.Stop(); }));
            timer.Start();
            d.ShowAsync();
        }

        void WireBeta(mux::FrameworkElement const& root)
        {
            if (auto t = Find<muxc::ToggleSwitch>(root, L"UpdateBeta"))
                t.Toggled(Here([](auto&& sender, auto&&)
                    {
                        if (g_betaQuiet || g.wiring) return;
                        auto t = sender.template as<muxc::ToggleSwitch>();
                        if (t.IsOn())
                        {
                            if (!Guarded(L"the beta question", [&] { AskBeta(t); })) SetBetaSwitch(t, false);
                            return;
                        }
                        SetBetaSwitch(t, false);
                        Send(L"update", 0, L"beta", JsonValue::CreateBooleanValue(false));
                    }));
        }

        // A field for a key or a token with its Save button: what was typed goes to `send` and is gone from the window.
        void WireSecret(mux::FrameworkElement const& root, const std::wstring& name, const std::wstring& button, std::function<void(winrt::hstring const&)> send)
        {
            auto field = Find<muxc::PasswordBox>(root, name);
            auto save = Find<muxc::Button>(root, button);
            if (!field || !save) return;
            field.PasswordChanged([weak = winrt::make_weak(save)](auto&& sender, auto&&)
            {
                if (auto b = weak.get()) b.IsEnabled(!sender.template as<muxc::PasswordBox>().Password().empty());
            });
            save.Click(Here([send, weak = winrt::make_weak(field)](auto&&, auto&&)
            {
                auto f = weak.get();
                if (!f) return;
                auto typed = f.Password();
                f.Password(L"");
                if (!typed.empty()) send(typed);
            }));
        }

        void OnClick(mux::FrameworkElement const& root, const std::wstring& name, const wchar_t* scope, double id, const wchar_t* key)
        {
            if (auto b = Find<muxc::Button>(root, name))
                b.Click(Here([scope, id, key](auto&&, auto&&) { Send(scope, id, key, JsonValue::CreateBooleanValue(true), false); }));
        }

        // The Undo bar (in the window, over the page's bottom): what was just removed or reset, and
        // Undo, for as long as the desktop's stays (undobar.rs: STAY_S, IN_S, OUT_S). It slides in
        // and out; the pointer on it, or the keyboard, holds its time.
        constexpr double kUndoStay = 8000, kUndoIn = 260, kUndoOut = 160, kUndoRefill = 200;
        void PaintUndoBar(mux::FrameworkElement const& root);

        muxc::Grid UndoBarOf()
        {
            auto root = g.window ? g.window.Content().try_as<mux::FrameworkElement>() : nullptr;
            return root ? Find<muxc::Grid>(root, L"UndoBar") : muxc::Grid{ nullptr };
        }

        bool Animates() { return winrt::Windows::UI::ViewManagement::UISettings().AnimationsEnabled(); }

        // One value of `of` to `to` in `ms`, by way of `key` (value, ms) if given.
        void Moves(mux::Media::Animation::Storyboard const& s, mux::DependencyObject const& of, const wchar_t* what, double to, double ms, bool eased, std::pair<double, double> key = { 0, 0 })
        {
            using namespace mux::Media::Animation;
            DoubleAnimationUsingKeyFrames a;
            auto add = [&](double v, double at, bool ease)
            {
                EasingDoubleKeyFrame k;
                k.KeyTime(KeyTimeHelper::FromTimeSpan(std::chrono::milliseconds((long long)at)));
                k.Value(v);
                if (ease) { CubicEase e; e.EasingMode(EasingMode::EaseOut); k.EasingFunction(e); }
                a.KeyFrames().Append(k);
            };
            if (key.second > 0) add(key.first, key.second, true);
            add(to, ms, eased);
            Storyboard::SetTarget(a, of);
            Storyboard::SetTargetProperty(a, what);
            s.Children().Append(a);
        }

        void HideUndoBar()
        {
            auto bar = UndoBarOf();
            auto& u = g.undo;
            if (u.timer) u.timer.Stop();
            if (!bar || !std::exchange(u.shown, false)) return;
            bar.IsHitTestVisible(false);
            if (!Animates()) { bar.Visibility(mux::Visibility::Collapsed); return; }
            u.slide = mux::Media::Animation::Storyboard();
            Moves(u.slide, bar, L"Opacity", 0, kUndoOut, false);
            Moves(u.slide, bar.RenderTransform(), L"Y", 14, kUndoOut, false);
            u.slide.Completed(Here([weak = winrt::make_weak(bar)](auto&&, auto&&)
                {
                    if (auto b = weak.get(); b && !g.undo.shown) b.Visibility(mux::Visibility::Collapsed);
                }));
            u.slide.Begin();
        }

        // The pointer or the keyboard came on it, or left it.
        void HoldUndoBar()
        {
            auto& u = g.undo;
            if (!u.shown || !u.timer) return;
            bool hold = u.over || u.focused;
            if (hold == !u.timer.IsRunning()) return;
            if (hold)
            {
                u.timer.Stop();
                u.left = std::max(0.0, u.left - (NowMs() - u.since));
                if (u.line) u.line.Pause();
                return;
            }
            u.since = NowMs();
            if (u.line) u.line.Resume();
            u.timer.Interval(std::chrono::milliseconds((long long)std::max(1.0, u.left)));
            u.timer.Start();
        }

        void ShowUndoBar(const wchar_t* key)
        {
            auto bar = UndoBarOf();
            if (!bar) return;
            auto root = g.window.Content().as<mux::FrameworkElement>();
            auto& u = g.undo;
            const std::wstring_view what = key;
            Find<muxc::TextBlock>(root, L"UndoBarText").Text(winrt::hstring(Unesc(Str(key))));
            // (As the desktop's: something went, or was put in place.)
            const bool went = what == L"undoneSaved" || what == L"undoneRule" || what == L"undoneEvent";
            Find<muxc::FontIcon>(root, L"UndoBarIcon").Glyph(went ? L"\xE74D" : L"\xE73E");
            PaintUndoBar(root);
            auto line = Find<muxc::Border>(root, L"UndoBarLine");
            auto length = line.RenderTransform().as<mux::Media::ScaleTransform>();
            const bool animates = Animates(), there = u.shown;
            const auto place = bar.RenderTransform().as<mux::Media::TranslateTransform>();
            // (Where they are now: a storyboard let go of gives them back what they were.)
            const double y = place.Y(), alpha = bar.Opacity(), len = length.ScaleX();
            const bool showing = bar.Visibility() == mux::Visibility::Visible;
            if (u.slide) u.slide.Stop();
            if (u.line) u.line.Stop();
            u.slide = u.line = nullptr;
            u.shown = true;
            u.left = kUndoStay;
            u.since = NowMs();
            bar.IsHitTestVisible(true);
            bar.Visibility(mux::Visibility::Visible);
            for (auto name : { L"UndoBarLine", L"UndoBarTrack" })
                Find<muxc::Border>(root, name).Visibility(animates ? mux::Visibility::Visible : mux::Visibility::Collapsed);
            if (animates && !there)
            {
                // (Going away just now: from there.)
                place.Y(showing ? y : 28);
                bar.Opacity(showing ? alpha : 0);
                u.slide = mux::Media::Animation::Storyboard();
                Moves(u.slide, bar, L"Opacity", 1, kUndoIn, true);
                Moves(u.slide, place, L"Y", 0, kUndoIn, true);
                u.slide.Begin();
            }
            else { place.Y(0); bar.Opacity(1); }
            if (animates)
            {
                // (Another change while it is there: the line fills up again, then runs.)
                length.ScaleX(there ? len : 1);
                u.line = mux::Media::Animation::Storyboard();
                Moves(u.line, length, L"ScaleX", 0, kUndoStay, false, there ? std::pair{ 1 - kUndoRefill / kUndoStay, kUndoRefill } : std::pair{ 0.0, 0.0 });
                u.line.Begin();
            }
            if (!u.timer)
            {
                u.timer = g.window.DispatcherQueue().CreateTimer();
                u.timer.IsRepeating(false);
                u.timer.Tick(Here([](auto&&, auto&&) { HideUndoBar(); }));
            }
            u.timer.Stop();
            u.timer.Interval(std::chrono::milliseconds((long long)kUndoStay));
            u.timer.Start();
            if (u.over || u.focused) HoldUndoBar();
            if (auto peer = mux::Automation::Peers::FrameworkElementAutomationPeer::FromElement(Find<muxc::TextBlock>(root, L"UndoBarText")))
                peer.RaiseAutomationEvent(mux::Automation::Peers::AutomationEvents::LiveRegionChanged);
        }

        void WireUndoBar(mux::FrameworkElement const& root)
        {
            auto bar = Find<muxc::Grid>(root, L"UndoBar");
            auto undo = Find<muxc::Button>(root, L"UndoBarBtn");
            if (!bar || !undo) return;
            g.undo = {};
            bar.PointerEntered(Here([](auto&&, auto&&) { g.undo.over = true; HoldUndoBar(); }));
            bar.PointerExited(Here([](auto&&, auto&&) { g.undo.over = false; HoldUndoBar(); }));
            undo.GotFocus(Here([](auto&& b, auto&&) { g.undo.focused = b.template as<muxc::Button>().FocusState() == mux::FocusState::Keyboard; HoldUndoBar(); }));
            undo.LostFocus(Here([](auto&&, auto&&) { g.undo.focused = false; HoldUndoBar(); }));
            undo.Click(Here([](auto&&, auto&&)
                {
                    HideUndoBar();
                    Send(L"app", 0, L"undo", JsonValue::CreateBooleanValue(true), false);
                }));
        }

        // What the Undo bar says once the core has removed or reset it (UndoReady), and in which
        // window it was asked for.
        const wchar_t* g_undoKey = nullptr;
        State* g_undoIn = nullptr;

        // A button that removes or resets something: asked first, then done, then (`undone`)
        // offered back on the Undo bar, if the core did it.
        void OnConfirm(mux::FrameworkElement const& root, const std::wstring& name, const wchar_t* ask, const wchar_t* body, const wchar_t* ok, const wchar_t* undone, std::function<void()> act)
        {
            auto b = Find<muxc::Button>(root, name);
            if (!b) return;
            b.Click(Here([ask, body, ok, undone, act](auto&&, auto&&)
                {
                    State* in = g_cur;
                    JsonObject d;
                    auto put = [&](const wchar_t* k, const wchar_t* key) { d.SetNamedValue(k, JsonValue::CreateStringValue(key ? Unesc(Str(key)) : L"")); };
                    d.SetNamedValue(L"kind", JsonValue::CreateStringValue(L"confirm"));
                    put(L"title", ask);
                    put(L"body", body);
                    put(L"ok", ok);
                    put(L"cancel", L"dlgCancel");
                    ShowDialog(d, [undone, act, in](JsonObject r)
                        {
                            if (!r.GetNamedBoolean(L"ok", false)) return;
                            FlushWaiting();
                            g_undoKey = undone;
                            g_undoIn = in;
                            act();
                        });
                }));
        }

        // A text field sends its text when it loses focus or on Enter (only if it changed).
        void OnText(mux::FrameworkElement const& root, const std::wstring& name, const wchar_t* scope, double id, const wchar_t* key)
        {
            auto t = Find<muxc::TextBox>(root, name);
            if (!t) return;
            auto orig = std::make_shared<std::wstring>(t.Text().c_str());
            auto commit = [orig, scope, id, key](muxc::TextBox const& t)
            {
                std::wstring now = t.Text().c_str();
                if (now == *orig) return;
                *orig = now;
                Send(scope, id, key, JsonValue::CreateStringValue(now));
            };
            t.LostFocus(Here([commit](auto&& sender, auto&&) { commit(sender.template as<muxc::TextBox>()); }));
            t.KeyDown(Here([commit](auto&& sender, mux::Input::KeyRoutedEventArgs const& e) { if (e.Key() == winrt::Windows::System::VirtualKey::Enter) commit(sender.template as<muxc::TextBox>()); }));
        }

        // ------------------------------------------------------------ numbers and colors
        // The sliders of the shown page (NumSlider), by name; their label and reset button follow.
        struct NumCtl { muxc::Grid row{ nullptr }; muxc::Slider slider{ nullptr }; };
        PerWindow<std::map<std::wstring, NumCtl>> g_sliders_;
#define g_sliders g_sliders_()

        // A slider's value text ("60%", "8 px") and its reset button (shown off the default).
        void PaintNum(const std::wstring& name)
        {
            auto it = g_nums.find(name);
            auto at = g_sliders.find(name);
            if (it == g_nums.end() || at == g_sliders.end()) return;
            auto const& [row, s] = at->second;
            auto const& n = it->second;
            std::wstring text = Num(std::round(s.Value() * 100.0) / 100.0) + (n.unit.empty() || n.unit == L"%" ? n.unit : L"\x00A0" + n.unit);
            if (n.def == kAutomaticMica && n.unit == L"%")
            {
                bool automatic = s.Value() == kAutomaticMica;
                if (automatic) text = L"Auto";
                winrt::hstring status = automatic ? winrt::hstring(Str(L"rightClickAuto")) : winrt::hstring{};
                if (mux::Automation::AutomationProperties::GetItemStatus(s) != status)
                    mux::Automation::AutomationProperties::SetItemStatus(s, status);
            }
            if (auto t = row.Children().GetAt(1).try_as<muxc::TextBlock>()) t.Text(winrt::hstring(text));
            if (s.IsEnabled() != n.enabled) s.IsEnabled(n.enabled);
            bool off = n.enabled && std::fabs(s.Value() - n.def) > 0.001;
            if (auto b = row.Children().GetAt(0).try_as<muxc::Button>()) b.Visibility(off ? mux::Visibility::Visible : mux::Visibility::Collapsed);
        }

        void PaintNums()
        {
            for (auto const& [name, c] : g_sliders) PaintNum(name);
        }

        // `reset`: for an automatic number (one that follows another setting until it is set),
        // what makes it automatic again; without it, a reset sets the default.
        void OnSlider(mux::FrameworkElement const& root, const std::wstring& name, std::function<void(double)> f, std::function<void()> reset = nullptr)
        {
            auto s = Find<muxc::Slider>(root, name);
            if (!s) return;
            auto row = Find<muxc::Grid>(root, name + L"Row");
            if (!row || row.Children().Size() < 3) return;
            g_sliders.insert_or_assign(name, NumCtl{ row, s });
            PaintNum(name);
            s.ValueChanged(Here([name, f](auto&&, mux::Controls::Primitives::RangeBaseValueChangedEventArgs const& e)
            {
                PaintNum(name);
                if (!g.wiring) f(e.NewValue());
            }));
            auto b = row.Children().GetAt(0).as<muxc::Button>();
            b.Click(Here([name, reset](auto&&, auto&&)
            {
                auto it = g_nums.find(name);
                auto at = g_sliders.find(name);
                if (it == g_nums.end() || at == g_sliders.end()) return;
                auto s = at->second.slider;
                // (The button goes away: the focus stays on the row.)
                s.Focus(mux::FocusState::Programmatic);
                if (!reset) { s.Value(it->second.def); return; }
                bool was = g.wiring;
                g.wiring = true;
                s.Value(it->second.def);
                g.wiring = was;
                reset();
            }));
        }

        // A color field's rows and its picker's button (ColorField). `owner`: the data the color is
        // in, under `key`; `set`: sends a pick.
        using ColorOwner = std::function<JsonObject()>;
        struct ColorCtl { std::wstring name; muxc::ComboBox list{ nullptr }; muxc::Button btn{ nullptr }; muxc::Border sw{ nullptr }; ColorOwner owner; std::wstring key; std::function<void(std::wstring)> set; };
        PerWindow<std::vector<ColorCtl>> g_colors_;
#define g_colors g_colors_()

        winrt::Windows::UI::Color ArgbColor(const std::wstring& hex)
        {
            uint32_t v = (uint32_t)wcstoul(hex.c_str() + 1, nullptr, 16);
            return { (uint8_t)(hex.size() > 7 ? v >> 24 : 255), (uint8_t)(v >> 16), (uint8_t)(v >> 8), (uint8_t)v };
        }

        bool IsHex(const std::wstring& c) { return c.size() == 7 && c[0] == L'#'; }

        // A sample uses the model's resolved colors, even for inherited schemes.
        // Paint in place so a slider drag never rebuilds the page.
        // A sample's icon, 96 x 96 premultiplied BGRA (read once).
        const std::vector<uint8_t>& SamplePixels(int i)
        {
            static std::vector<uint8_t> all[std::size(kSampleApps)];
            auto& px = all[i];
            if (!px.empty()) return px;
            px.resize(96 * 96 * 4);
            winrt::com_ptr<IWICImagingFactory> f;
            winrt::com_ptr<IWICBitmapDecoder> d;
            winrt::com_ptr<IWICBitmapFrameDecode> frame;
            winrt::com_ptr<IWICFormatConverter> c;
            std::wstring file = ExeDir() + L"\\settings\\apps\\" + kSampleApps[i] + L".png";
            HRESULT hr = CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(f.put()));
            if (SUCCEEDED(hr)) hr = f->CreateDecoderFromFilename(file.c_str(), nullptr, GENERIC_READ, WICDecodeMetadataCacheOnDemand, d.put());
            if (SUCCEEDED(hr)) hr = d->GetFrame(0, frame.put());
            if (SUCCEEDED(hr)) hr = f->CreateFormatConverter(c.put());
            if (SUCCEEDED(hr)) hr = c->Initialize(frame.get(), GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, nullptr, 0, WICBitmapPaletteTypeCustom);
            if (SUCCEEDED(hr)) hr = c->CopyPixels(nullptr, 96 * 4, (UINT)px.size(), px.data());
            if (FAILED(hr)) Log(L"settings: %s: 0x%08X", file.c_str(), (unsigned)hr);
            return px;
        }

        // A sample's icon tinted as the desktop does it (iconfx.rs, `tint_ramp`): how bright each
        // spot is picks its shade, from nearly black over the color to nearly white; its own
        // colors stay under it where the tint is not at full strength.
        void TintSample(muxc::Border const& b, int i, const std::wstring& tint, double strength)
        {
            auto image = b.Child().try_as<muxc::Image>();
            if (!image) return;
            if (!IsHex(tint) || strength <= 0)
            {
                if (image.Source().try_as<mux::Media::Imaging::BitmapImage>()) return; // (its own colors already)
                std::wstring uri = std::wstring(L"ms-appx:///settings/apps/") + kSampleApps[i] + L".png";
                image.Source(mux::Media::Imaging::BitmapImage(winrt::Windows::Foundation::Uri(uri)));
                return;
            }
            auto& from = SamplePixels(i);
            auto t = ArgbColor(tint);
            const double rgb[3] = { t.B / 255.0, t.G / 255.0, t.R / 255.0 };
            double ramp[5][3];
            for (int c = 0; c < 3; c++)
            {
                ramp[0][c] = rgb[c] * 0.16;
                ramp[1][c] = rgb[c] * 0.55;
                ramp[2][c] = rgb[c];
                ramp[3][c] = rgb[c] + (1 - rgb[c]) * 0.42;
                ramp[4][c] = rgb[c] + (1 - rgb[c]) * 0.8;
            }
            auto out = image.Source().try_as<mux::Media::Imaging::WriteableBitmap>();
            if (!out) out = mux::Media::Imaging::WriteableBitmap(96, 96);
            uint8_t* to = out.PixelBuffer().data();
            for (size_t p = 0; p + 3 < from.size(); p += 4)
            {
                const double a = from[p + 3] / 255.0;
                const double l = a > 0 ? std::min(1.0, (0.0722 * from[p] + 0.7152 * from[p + 1] + 0.2126 * from[p + 2]) / 255.0 / a) * 4 : 0;
                const int n = std::min(3, (int)l);
                for (int c = 0; c < 3; c++)
                {
                    const double shade = (ramp[n][c] + (ramp[n + 1][c] - ramp[n][c]) * (l - n)) * a * 255;
                    to[p + c] = (uint8_t)std::lround(from[p + c] + (shade - from[p + c]) * strength);
                }
                to[p + 3] = from[p + 3];
            }
            out.Invalidate();
            if (image.Source() != out) image.Source(out);
        }

        void PaintAppearanceSample(mux::FrameworkElement const& root)
        {
            if (g.page == L"search")
            {
                auto sample = Find<muxc::Border>(root, L"SearchSample");
                if (!sample) return;
                auto se = g.data.GetNamedObject(L"search", JsonObject());
                auto lk = se.GetNamedObject(L"look", JsonObject());
                bool collapsed = se.GetNamedBoolean(L"collapsed", false);
                double h = lk.GetNamedNumber(L"height", 32), w = collapsed ? h : se.GetNamedNumber(L"width", 220);
                auto brush = [&](const wchar_t* key, const wchar_t* fallback, double opacity)
                {
                    std::wstring hex = lk.GetNamedString(key, fallback).c_str();
                    auto c = ArgbColor(IsHex(hex) ? hex : fallback);
                    c.A = (uint8_t)std::lround(255 * std::clamp(opacity, 0.0, 1.0));
                    return mux::Media::SolidColorBrush(c);
                };
                sample.Width(w);
                sample.Height(h);
                sample.Opacity(lk.GetNamedNumber(L"rest", 1));
                sample.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(std::min(h * 0.5, lk.GetNamedNumber(L"radius", 4))));
                sample.Background(brush(L"background", L"#202020", lk.GetNamedNumber(L"opacity", 0.9)));
                sample.BorderBrush(brush(L"outlineRgb", L"#FFFFFF", lk.GetNamedNumber(L"outlineAlpha", 0.11)));
                sample.BorderThickness(mux::ThicknessHelper::FromUniformLength(lk.GetNamedString(L"outline", L"") == L"none" ? 0 : lk.GetNamedNumber(L"outlineW", 1)));
                if (auto f = Find<muxc::Border>(root, L"SearchFrost"))
                {
                    f.Width(w);
                    f.Height(h);
                    f.CornerRadius(sample.CornerRadius());
                    f.Opacity(lk.GetNamedBoolean(L"blur", true) ? sample.Opacity() : 0.0);
                }
                auto ink = brush(L"foreground", L"#FFFFFF", 1);
                auto icon = Find<muxc::FontIcon>(root, L"SearchSampleIcon");
                const bool classic = lk.GetNamedString(L"style", L"") == L"classic", glass = lk.GetNamedString(L"style", L"") == L"glass", front = classic || glass;
                icon.Foreground(classic ? brush(L"accent", L"#FFFFFF", 1) : ink);
                // (WinUI's text box on its material: a fill a little lighter, a line that is strong at the bottom.)
                auto fore = ArgbColor(IsHex(std::wstring(lk.GetNamedString(L"foreground", L"").c_str())) ? std::wstring(lk.GetNamedString(L"foreground", L"").c_str()) : std::wstring(L"#FFFFFF"));
                const bool light = fore.R + fore.G + fore.B < 384;
                if (auto fill = Find<muxc::Border>(root, L"SearchSampleFill"))
                {
                    fill.Background(mux::Media::SolidColorBrush(ArgbColor(front ? L"#00FFFFFF" : light ? L"#B3FFFFFF" : L"#0FFFFFFF")));
                    fill.CornerRadius(sample.CornerRadius());
                }
                if (auto line = Find<muxc::Border>(root, L"SearchSampleLine"))
                {
                    line.BorderBrush(mux::Media::SolidColorBrush(ArgbColor(light ? L"#72000000" : L"#8BFFFFFF")));
                    line.BorderThickness({ 0, 0, 0, lk.GetNamedBoolean(L"usualLine", true) ? 1.0 : 0.0 });
                    line.CornerRadius(sample.CornerRadius());
                }
                auto row = Find<muxc::Grid>(root, L"SearchSampleRow");
                row.Padding(mux::ThicknessHelper::FromLengths(collapsed ? 0 : 10, 0, collapsed ? 0 : 13, 0));
                // (The old one has it in front.)
                row.ColumnDefinitions().GetAt(0).Width(front && !collapsed ? mux::GridLengthHelper::Auto() : mux::GridLengthHelper::FromValueAndType(1, mux::GridUnitType::Star));
                row.ColumnDefinitions().GetAt(1).Width(front && !collapsed ? mux::GridLengthHelper::FromValueAndType(1, mux::GridUnitType::Star) : mux::GridLengthHelper::Auto());
                muxc::Grid::SetColumn(icon, collapsed || front ? 0 : 2);
                muxc::Grid::SetColumnSpan(icon, collapsed ? 3 : 1);
                icon.HorizontalAlignment(mux::HorizontalAlignment::Center);
                icon.FontSize(collapsed ? 14 : 12);
                for (auto key : { L"SearchSampleText", L"SearchSampleHint" })
                {
                    auto t = Find<muxc::TextBlock>(root, key);
                    bool hint = std::wstring_view(key) == L"SearchSampleHint";
                    muxc::Grid::SetColumn(t, (hint ? 1 : 0) + (front ? 1 : 0));
                    t.Visibility(!collapsed && (!hint || (lk.GetNamedBoolean(L"hint", false) && w >= 220)) ? mux::Visibility::Visible : mux::Visibility::Collapsed);
                    if (!hint) t.FontSize(h < 32 ? 12 : h > 32 ? 16 : 14);
                    t.Foreground(ink);
                    t.Opacity(hint ? 0.55 : 0.77);
                }
            }
            if (g.page != L"icons" && g.page != L"blend") return;
            auto ic = g.data.GetNamedObject(L"icons", JsonObject());
            std::wstring tint = ic.GetNamedString(L"tint", L"").c_str();
            if (tint == L"box") tint = g.data.GetNamedObject(L"default", JsonObject()).GetNamedString(L"color", L"").c_str();
            if (tint.empty() && ic.GetNamedString(L"tint", L"") == L"box") tint = L"#" + AccentRgb();
            double strength = IsHex(tint) ? ic.GetNamedNumber(L"tintStrength", 1) : 0;
            if (g.page == L"blend")
            {
                double level = ic.GetNamedBoolean(L"blend", false) ? ic.GetNamedNumber(L"blendStrength", 0.8) : 0;
                bool boxes = ic.GetNamedBoolean(L"blendBoxes", true);
                for (auto prefix : { L"blended", L"icons_only" })
                {
                    const double v = (boxes == (std::wstring_view(prefix) == L"blended")) ? level : 0;
                    auto layer = [&](const wchar_t* suffix, double opacity) {
                        if (auto sample = Find<muxc::Border>(root, L"Sample_" + std::wstring(prefix) + suffix))
                            sample.Opacity(std::clamp(opacity, 0.0, 1.0));
                    };
                    layer(L"40", v / 0.4);
                    layer(L"", (v - 0.4) / 0.4);
                    layer(L"100", (v - 0.8) / 0.2);
                }
                return;
            }
            for (int i = 0; i < 5; ++i)
                if (auto b = Find<muxc::Border>(root, L"EffectIcon" + std::to_wstring(i)))
                    TintSample(b, i, tint, strength);
        }

        enum class SampleUnit { Pixels, Percent, Transparency };
        void SampleSlider(mux::FrameworkElement const& root, const wchar_t* name, const wchar_t* key, SampleUnit unit)
        {
            OnSlider(root, name, [weak = winrt::make_weak(root), page = g.page, key, unit](double v)
            {
                if (page != g.page) return;
                const wchar_t* scope = page == L"search" ? L"search" : L"icons";
                auto data = g.data.GetNamedObject(scope);
                std::wstring field = key;
                if (field.starts_with(L"look."))
                {
                    data = data.GetNamedObject(L"look");
                    field.erase(0, 5);
                }
                if (unit != SampleUnit::Pixels) v /= 100;
                if (unit == SampleUnit::Transparency) v = 1 - v;
                auto value = JsonValue::CreateNumberValue(v);
                data.SetNamedValue(field, value);
                if (auto sample = weak.get()) PaintAppearanceSample(sample);
                Send(scope, 0, key, value);
            });
        }

        // The frame of a preset in use.
        // A theme brush as the window's content sees it: the window's own accent first.
        mux::Media::Brush ThemeBrush(const wchar_t* key)
        {
            auto k = winrt::box_value(key);
            if (g.window)
                if (auto root = g.window.Content().try_as<mux::FrameworkElement>(); root && root.Resources().HasKey(k))
                    return root.Resources().Lookup(k).try_as<mux::Media::Brush>();
            return mux::Application::Current().Resources().TryLookup(k).try_as<mux::Media::Brush>();
        }

        mux::Media::Brush AccentBrush()
        {
            auto b = ThemeBrush(L"AccentFillColorDefaultBrush");
            return b ? b : mux::Media::SolidColorBrush(ArgbColor(L"#" + AccentRgb()));
        }

        // A style choice marked in use or not (DbxPresetButtonStyle: its ring).
        void MarkTile(muxc::Button const& b, bool on)
        {
            auto clear = mux::Media::SolidColorBrush(winrt::Windows::UI::Colors::Transparent());
            mux::Automation::AutomationProperties::SetItemStatus(b, on ? Unesc(Str(L"lookSelected")) : L"");
            b.BorderBrush(on ? AccentBrush() : clear);
            auto onAccent = ThemeBrush(L"TextOnAccentFillColorPrimaryBrush");
            b.Foreground(on ? (onAccent ? onAccent : mux::Media::SolidColorBrush(winrt::Windows::UI::Colors::White())) : clear);
        }

        void PaintColors()
        {
            // (Only what changed: a refresh repainted every swatch of a page with dozens.)
            for (auto const& c : g_colors)
            {
                std::wstring cur = c.owner().GetNamedString(c.key, L"").c_str();
                auto vis = IsHex(cur) ? mux::Visibility::Visible : mux::Visibility::Collapsed;
                if (c.btn.Visibility() != vis) c.btn.Visibility(vis);
                if (!IsHex(cur)) continue;
                auto want = ArgbColor(cur);
                auto now = c.sw.Background().try_as<mux::Media::SolidColorBrush>();
                if (!now || now.Color() != want) c.sw.Background(mux::Media::SolidColorBrush(want));
            }
        }

        // A box or a widget in the data, or a part of it ("style", a widget's "opts").
        ColorOwner ItemOwner(bool widget, double id, const wchar_t* part = nullptr)
        {
            return [widget, id, part]() -> JsonObject
            {
                auto list = widget ? g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedArray(L"list", JsonArray()) : g.data.GetNamedArray(L"boxes", JsonArray());
                for (auto const& v : list)
                    if (auto o = v.GetObject(); o.GetNamedNumber(L"id", 0) == id) return part ? o.GetNamedObject(part, JsonObject()) : o;
                return JsonObject();
            };
        }

        ColorCtl const* ColorNamed(const std::wstring& name)
        {
            for (auto const& c : g_colors)
                if (c.name == name) return &c;
            return nullptr;
        }

        // A color picked: into the shown data at once (the next refresh says the same), to the core.
        void SetColor(const std::wstring& name, const std::wstring& v)
        {
            auto c = ColorNamed(name);
            if (!c || g.wiring) return;
            c->owner().SetNamedValue(c->key, JsonValue::CreateStringValue(v));
            auto set = c->set;
            set(v);
            PaintColors();
        }

        // Any color, in a picker under the field's button (made when it is asked for: a page has
        // dozens of color fields).
        void PickColor(const std::wstring& name)
        {
            auto c = ColorNamed(name);
            if (!c || !c->btn.IsLoaded() || c->btn.Visibility() != mux::Visibility::Visible) return;
            muxc::ColorPicker cp;
            cp.ColorSpectrumShape(muxc::ColorSpectrumShape::Ring);
            cp.IsAlphaEnabled(false);
            cp.IsMoreButtonVisible(false);
            cp.IsColorChannelTextInputVisible(false);
            std::wstring cur = c->owner().GetNamedString(c->key, L"").c_str();
            if (IsHex(cur)) cp.Color(ArgbColor(cur));
            cp.ColorChanged([name](auto&&, muxc::ColorChangedEventArgs const& e)
            {
                auto k = e.NewColor();
                wchar_t h[16]; swprintf_s(h, L"#%02X%02X%02X", k.R, k.G, k.B);
                // (One of many while the ring is dragged: see g_liveSend.)
                struct FlagGuard { bool& flag; bool prev; ~FlagGuard() { flag = prev; } };
                {
                    FlagGuard liveGuard{ g_liveSend, std::exchange(g_liveSend, true) };
                    SetColor(name, h);
                }
                // (A listed color changed with the button beside it is the person's own now.)
                if (auto c = ColorNamed(name))
                {
                    int last = (int)c->list.Items().Size() - 1;
                    if (!g.wiring && c->list.SelectedIndex() != last)
                    {
                        FlagGuard wireGuard{ g.wiring, std::exchange(g.wiring, true) };
                        c->list.SelectedIndex(last);
                    }
                }
            });
            muxc::Flyout fl;
            fl.Placement(muxc::Primitives::FlyoutPlacementMode::Bottom);
            fl.Content(cp);
            fl.ShowAt(c->btn);
        }

        void WireColor(mux::FrameworkElement const& root, const std::wstring& name, ColorOwner owner, const std::wstring& key, std::function<void(std::wstring)> set,
                       std::function<std::wstring()> fallback = {})
        {
            auto c = Find<muxc::ComboBox>(root, name);
            auto b = Find<muxc::Button>(root, name + L"Btn");
            auto sw = Find<muxc::Border>(root, name + L"Sw");
            if (!c || !b || !sw) return;
            // The palette can be opened before the delayed page-wide pass.
            SmoothAll(c);
            // (A group opened again has its cards made anew: they take the old ones' place.)
            auto was = std::find_if(g_colors.begin(), g_colors.end(), [&](ColorCtl const& x) { return x.name == name; });
            if (was != g_colors.end()) *was = { name, c, b, sw, owner, key, set };
            else g_colors.push_back({ name, c, b, sw, owner, key, set });
            c.SelectionChanged(Here([name, owner, key, fallback](auto&& sender, auto&&)
            {
                if (g.wiring) return;
                std::wstring v = Tag(sender.template as<muxc::ComboBox>(), L"");
                if (v != L"custom") { SetColor(name, v); return; }
                // Any color: from the one there was (else the accent), its picker open.
                auto o = owner();
                std::wstring was = o.GetNamedString(key, L"").c_str();
                if (was == L"same") was = o.GetNamedString(L"color", L"").c_str();
                if (!IsHex(was) && fallback) was = fallback();
                SetColor(name, IsHex(was) ? was : L"#" + AccentRgb());
                sender.template as<muxc::ComboBox>().DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, Here([name] { PickColor(name); }));
            }));
            b.Click(Here([name](auto&&, auto&&) { PickColor(name); }));
        }

        void WireStyle(mux::FrameworkElement const& root, const std::wstring& prefix, const wchar_t* scope, double id)
        {
            std::wstring sc = scope;
            WireColor(root, prefix + L"Color", sc == L"default" ? ColorOwner([] { return g.data.GetNamedObject(L"default", JsonObject()); }) : ItemOwner(sc == L"widget", id, L"style"), L"color",
                      [sc, id](std::wstring v) { Send(sc.c_str(), id, L"color", JsonValue::CreateStringValue(v)); });
            OnSlider(root, prefix + L"Opacity", [sc, id](double v) { Send(sc.c_str(), id, L"opacity", JsonValue::CreateNumberValue(1.0 - v / 100.0)); });
            OnSlider(root, prefix + L"Clear", [sc, id](double v) { Send(sc.c_str(), id, L"clear", JsonValue::CreateNumberValue(v / 100.0)); });
            OnSlider(root, prefix + L"ClearFrost", [sc, id](double v) { Send(sc.c_str(), id, L"clear", JsonValue::CreateNumberValue(1.0 - v / 100.0)); });
            OnSlider(root, prefix + L"Blur", [sc, id](double v) { Send(sc.c_str(), id, L"blur", JsonValue::CreateNumberValue(v)); });
        }

        void Build();

        // A fine-tuning change: the preset no longer matches (the next refresh says if it does).
        // ------------------------------------------------------------ Look > Selection
        bool SelIs(JsonObject const& s, JsonObject const& p)
        {
            for (const wchar_t* k : { L"shape", L"color", L"hoverColor", L"outline", L"anim" })
                if (s.GetNamedString(k, L"") != p.GetNamedString(k, L"")) return false;
            for (const wchar_t* k : { L"radius", L"hover", L"strength" })
                if (std::fabs(s.GetNamedNumber(k, 0) - p.GetNamedNumber(k, 0)) > 0.005) return false;
            if (p.GetNamedString(L"outline", L"") != L"none" && std::fabs(s.GetNamedNumber(L"outlineW", 0) - p.GetNamedNumber(L"outlineW", 0)) > 0.005) return false;
            return s.GetNamedBoolean(L"drop", true) == p.GetNamedBoolean(L"drop", true) && s.GetNamedBoolean(L"brighten", true) == p.GetNamedBoolean(L"brighten", true);
        }

        // The page owns its preview elements. Its event handlers hold the preview weakly.
        struct SelView
        {
            struct Item { muxc::Button button{ nullptr }; muxc::Border hover{ nullptr }, on{ nullptr }, icon{ nullptr }, name{ nullptr }; bool over = false, selected = false; };
            std::vector<Item> items;
            std::vector<std::pair<std::wstring, muxc::Button>> presets;
            muxc::Border band{ nullptr };
        };
        PerWindow<std::shared_ptr<SelView>> g_sel_;
#define g_sel g_sel_()

        // `live`: after a click or the pointer (else set at once: the page is being made).
        void PaintSelItem(SelView::Item const& it, bool live = true)
        {
            auto s = SelData();
            bool anim = live && s.GetNamedString(L"anim", L"fade") != L"none" && winrt::Windows::UI::ViewManagement::UISettings().AnimationsEnabled();
            auto set = [&](muxc::Border const& b, SelMark const& m, bool on)
            {
                if (!b) return;
                b.Background(mux::Media::SolidColorBrush(ArgbColor(m.fill)));
                b.BorderBrush(mux::Media::SolidColorBrush(ArgbColor(m.line)));
                b.BorderThickness(mux::ThicknessHelper::FromUniformLength(m.width));
                b.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(m.radius));
                // (Apart from the name: 4 px around the icon, its line outside.)
                const bool apart = SelApart(s) && b != it.name;
                if (b != it.name)
                {
                    b.Width(apart ? 54 + 2 * m.width : std::nan(""));
                    b.Height(apart ? 54 + 2 * m.width : std::nan(""));
                    b.VerticalAlignment(apart ? mux::VerticalAlignment::Center : mux::VerticalAlignment::Stretch);
                    // (The icon is above the middle by half of its name and the gap.)
                    b.Margin(mux::ThicknessHelper::FromLengths(0, 0, 0, apart ? 24 : 0));
                }
                double to = on ? 1.0 : 0.0;
                if (b.Opacity() == to) return;
                mux::ScalarTransition t{ nullptr };
                if (anim) { t = mux::ScalarTransition(); t.Duration(std::chrono::milliseconds(on ? 120 : 200)); }
                b.OpacityTransition(t);
                b.Opacity(to);
            };
            if (it.button) mux::Automation::AutomationProperties::SetItemStatus(it.button, it.selected ? Unesc(Str(L"lookSelected")) : L"");
            set(it.hover, SelMarkOf(s, false, false), it.over && !it.selected);
            set(it.on, SelMarkOf(s, true, it.over), it.selected);
            set(it.name, { SelLabel(s), L"#00000000", 0, (std::min)(s.GetNamedNumber(L"radius", 8.0), 8.0) }, it.selected && SelApart(s));
            if (auto ic = it.icon)
            {
                mux::Vector3Transition t{ nullptr };
                if (anim) { t = mux::Vector3Transition(); t.Duration(std::chrono::milliseconds(it.over ? 120 : 200)); }
                ic.ScaleTransition(t);
                ic.CenterPoint({ 24.0f, 24.0f, 0.0f });
                float k = it.over && s.GetNamedString(L"anim", L"") == L"grow" ? 1.07f : 1.0f;
                ic.Scale({ k, k, 1.0f });
            }
        }

        // The sample and the preset in use.
        void PaintSel()
        {
            if (!g_sel) return;
            auto s = SelData();
            for (auto const& it : g_sel->items) PaintSelItem(it, false);
            for (auto const& v : s.GetNamedArray(L"presets", JsonArray()))
            {
                auto p = v.GetObject();
                for (auto const& [id, b] : g_sel->presets)
                    if (id == p.GetNamedString(L"id", L"").c_str())
                        MarkTile(b, SelIs(s, p));
            }
            // The rectangle, as `paint_band_mark` draws it.
            if (auto b = g_sel->band)
            {
                std::wstring pick = s.GetNamedString(L"bandColor", L"accent").c_str();
                std::wstring rgb = SelRgb(pick == L"same" ? std::wstring(s.GetNamedString(L"color", L"").c_str()) : pick);
                bool gray = rgb.empty(), line = s.GetNamedBoolean(L"bandLine", true);
                const wchar_t* c = gray ? L"FFFFFF" : rgb.c_str();
                b.Background(mux::Media::SolidColorBrush(ArgbColor(Argb(s.GetNamedNumber(L"bandStrength", 0.30) * (gray ? 0.5 : 1.0), c))));
                b.BorderBrush(mux::Media::SolidColorBrush(ArgbColor(Argb(gray ? 0.6 : 0.85, c))));
                b.BorderThickness(mux::ThicknessHelper::FromUniformLength(line ? 1.0 : 0.0));
                b.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(s.GetNamedNumber(L"bandRadius", 2.0)));
            }
            g_nums[L"SelOutlineW"].enabled = s.GetNamedString(L"outline", L"none") != L"none";
            PaintNum(L"SelOutlineW");
        }

        // A change made on the page: to the core, and to what the page shows.
        void SetSel(const wchar_t* key, IJsonValue const& value)
        {
            if (g.wiring) return;
            SelData().SetNamedValue(key, value);
            Send(L"select", 0, key, value);
            PaintSel();
        }

        void WireSelect(mux::FrameworkElement const& root)
        {
            g_sel = nullptr;
            if (!Find<mux::FrameworkElement>(root, L"SelSample")) return;
            g_sel = std::make_shared<SelView>();
            auto view = g_sel;
            std::weak_ptr<SelView> weak = view;
            for (int i = 0; i < 5; i++)
            {
                std::wstring n = std::to_wstring(i);
                SelView::Item it;
                it.hover = Find<muxc::Border>(root, L"SelHov" + n);
                it.on = Find<muxc::Border>(root, L"SelOn" + n);
                it.icon = Find<muxc::Border>(root, L"SelIcon" + n);
                it.name = Find<muxc::Border>(root, L"SelName" + n);
                it.selected = i == 1;
                auto item = it.button = Find<muxc::Button>(root, L"SelItem" + n);
                view->items.push_back(it);
                if (!item) continue;
                auto over = [weak, i](bool on)
                {
                    if (auto view = weak.lock())
                    {
                        view->items[i].over = on;
                        PaintSelItem(view->items[i]);
                    }
                };
                item.PointerEntered([over](auto&&, auto&&) { over(true); });
                item.PointerExited([over](auto&&, auto&&) { over(false); });
                item.PointerCanceled([over](auto&&, auto&&) { over(false); });
                item.GotFocus(Here([over](auto&& sender, auto&&) { if (sender.template as<muxc::Button>().FocusState() == mux::FocusState::Keyboard) over(true); }));
                item.LostFocus(Here([over](auto&&, auto&&) { over(false); }));
                item.Click(Here([weak, i](auto&&, auto&&)
                {
                    auto view = weak.lock();
                    if (!view) return;
                    // As on the desktop: the one clicked, or with Ctrl one more or less.
                    bool ctrl = GetKeyState(VK_CONTROL) < 0;
                    for (int k = 0; k < (int)view->items.size(); k++)
                    {
                        auto& it = view->items[k];
                        if (k == i) it.selected = ctrl ? !it.selected : true;
                        else if (!ctrl) it.selected = false;
                        PaintSelItem(it);
                    }
                }));
            }
            // A click beside the icons: none selected.
            if (auto all = Find<muxc::Grid>(root, L"SelSample"))
                all.Tapped([weak](auto&& sender, mux::Input::TappedRoutedEventArgs const& e)
                {
                    if (e.OriginalSource() != sender.template as<winrt::Windows::Foundation::IInspectable>()) return;
                    auto view = weak.lock();
                    if (!view) return;
                    for (auto& it : view->items) { it.selected = false; PaintSelItem(it); }
                });
            for (auto const& v : SelData().GetNamedArray(L"presets", JsonArray()))
            {
                std::wstring id = v.GetObject().GetNamedString(L"id", L"").c_str();
                auto b = Find<muxc::Button>(root, L"SelPreset_" + id);
                if (!b) continue;
                view->presets.emplace_back(id, b);
                b.Click(Here([id](auto&&, auto&&)
                {
                    if (g.wiring) return;
                    auto s = SelData();
                    for (auto const& v : s.GetNamedArray(L"presets", JsonArray()))
                        if (auto p = v.GetObject(); id == p.GetNamedString(L"id", L"").c_str())
                            for (auto const& kv : p)
                                if (kv.Key() != L"id") s.SetNamedValue(kv.Key(), kv.Value());
                    // (The core answers with the settings; that sets the controls.)
                    Send(L"select", 0, L"preset", JsonValue::CreateStringValue(id));
                    PaintSel();
                }));
            }
            auto color = [&](const wchar_t* name, const wchar_t* key)
            {
                WireColor(root, name, SelData, key, [key](std::wstring v) { SetSel(key, JsonValue::CreateStringValue(v)); });
            };
            color(L"SelColor", L"color");
            color(L"SelHoverColor", L"hoverColor");
            color(L"SelBandColor", L"bandColor");
            view->band = Find<muxc::Border>(root, L"SelBandDemo");
            auto num = [&](const wchar_t* name, const wchar_t* key, double per)
            {
                OnSlider(root, name, [key, per](double v) { SetSel(key, JsonValue::CreateNumberValue(v / per)); });
            };
            num(L"SelStrength", L"strength", 100);
            num(L"SelHover", L"hover", 100);
            num(L"SelRadius", L"radius", 1);
            num(L"SelOutlineW", L"outlineW", 1);
            num(L"SelBandStrength", L"bandStrength", 100);
            num(L"SelBandRadius", L"bandRadius", 1);
            OnCombo(root, L"SelShape", [](std::wstring v) { SetSel(L"shape", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"SelOutline", [](std::wstring v) { SetSel(L"outline", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"SelAnim", [](std::wstring v) { SetSel(L"anim", JsonValue::CreateStringValue(v)); });
            auto flag = [&](const wchar_t* name, const wchar_t* key)
            {
                OnToggle(root, name, L"select", key);
                if (auto t = Find<muxc::ToggleSwitch>(root, name))
                    t.Toggled(Here([key](auto&& sender, auto&&)
                    {
                        if (g.wiring) return;
                        SelData().SetNamedValue(key, JsonValue::CreateBooleanValue(sender.template as<muxc::ToggleSwitch>().IsOn()));
                        PaintSel();
                    }));
            };
            flag(L"SelBright", L"brighten");
            flag(L"SelDrop", L"drop");
            flag(L"SelBandLine", L"bandLine");
            PaintSel();
        }

        // Look's presets: the one in use has the frame (none after a change here, until the core
        // says otherwise).
        PerWindow<std::vector<std::pair<std::wstring, muxc::Button>>> g_presets_;
#define g_presets g_presets_()
        struct MenuPreview
        {
            struct Row
            {
                muxc::Border frame{ nullptr }, hover{ nullptr }, pressed{ nullptr };
                muxc::FontIcon icon{ nullptr }, hint{ nullptr };
                muxc::TextBlock text{ nullptr }, key{ nullptr };
                muxc::Grid in{ nullptr };
            };
            muxc::Border frame{ nullptr }, shadow{ nullptr }, rule{ nullptr }, frost{ nullptr };
            Row rows[std::size(kMenuSampleIcons)];
            Row* active = nullptr;
            bool pressing = false;
            mux::Media::SolidColorBrush text{ nullptr }, hoverText{ nullptr }, hint{ nullptr };
            bool glass = false;
            std::vector<std::pair<std::wstring, muxc::Button>> designs;
            std::wstring design;

            void PaintHighlight(Row const& row) const
            {
                bool over = &row == active;
                row.hover.Opacity(over && !pressing ? 1 : 0);
                row.pressed.Opacity(over && pressing ? 1 : 0);
                row.text.Foreground(over ? hoverText : text);
                // (On Glass all of the marked one is white.)
                if (glass && row.key) row.key.Foreground(over ? hoverText : hint);
            }
        };
        PerWindow<std::unique_ptr<MenuPreview>> g_menuPreview_;
#define g_menuPreview g_menuPreview_()

        JsonObject MenuPaletteRoles(JsonObject const& m)
        {
            auto id = m.GetNamedString(L"palette", L"windows");
            for (auto const& v : m.GetNamedArray(L"palettes", JsonArray()))
                if (auto p = v.GetObject(); p.GetNamedString(L"id") == id)
                    return p.GetNamedObject(L"roles", JsonObject());
            return m.GetNamedObject(L"resolved", JsonObject());
        }

        void PaintMenu()
        {
            if (!g_menuPreview) return;
            auto& view = *g_menuPreview;
            auto m = MenuData();
            auto colors = m.GetNamedObject(L"colors", JsonObject()), resolved = m.GetNamedObject(L"resolved", JsonObject());
            bool dark = m.GetNamedBoolean(L"dark", true), blur = m.GetNamedBoolean(L"blur", true);
            // Drawn as `GlassMenu.h` does it.
            const bool glass = m.GetNamedBoolean(L"glass", false);
            view.glass = glass;
            auto rgb = [&](const wchar_t* role, const wchar_t* fallback) -> std::wstring
            {
                auto c = colors.GetNamedString(role, L"");
                // Reset writes an empty override before the model sends fresh colors.
                if (c.empty()) c = (colors.HasKey(role) ? MenuPaletteRoles(m) : resolved).GetNamedString(role, L"");
                return IsHex(c.c_str()) ? c.c_str() : fallback;
            };
            auto brush = [](std::wstring const& c) { return mux::Media::SolidColorBrush(ArgbColor(c)); };
            auto text = rgb(L"text", dark ? L"#FFFFFF" : L"#1A1A1A");
            auto hoverText = rgb(L"hoverText", text.c_str());
            auto icon = rgb(L"icon", text.c_str());
            auto hover = rgb(L"hover", dark ? L"#3A3A3A" : L"#E4E4E4");
            if (glass && m.GetNamedString(L"palette", L"windows") == L"windows" && colors.GetNamedString(L"hover", L"").empty())
            {
                const auto a = winrt::Windows::UI::ViewManagement::UISettings().GetColorValue(winrt::Windows::UI::ViewManagement::UIColorType::Accent);
                wchar_t s[8];
                swprintf_s(s, L"#%02X%02X%02X", a.R, a.G, a.B);
                hover = s;
                if (colors.GetNamedString(L"hoverText", L"").empty()) hoverText = dbx::InkOn(a).R ? L"#FFFFFF" : L"#1A1A1A";
            }
            auto bg = rgb(L"bg", L"");
            const bool paletteBackground = !bg.empty();
            if (!paletteBackground) bg = dark ? L"#2B2B2B" : L"#F9F9F9";
            const auto opacity = m.GetNamedNumber(L"opacity", 0.9);
            auto surface = [&](const wchar_t* role, const std::wstring& hex)
            {
                auto c = ArgbColor(hex);
                if (std::wstring_view(role) == L"separator")
                    c = dbx::MenuDivider(c, colors.GetNamedString(role, L"").empty() ? ArgbColor(text) : c, blur, opacity);
                else if (paletteBackground && (std::wstring_view(role) == L"hover" || std::wstring_view(role) == L"pressed"))
                    c = dbx::MenuHighlight(ArgbColor(bg), c, blur, opacity);
                else c.A = dbx::MenuAlpha(blur, opacity, role);
                return mux::Media::SolidColorBrush(c);
            };
            auto pressed = surface(L"pressed", rgb(L"pressed", hover.c_str()));
            auto highlight = surface(L"hover", hover);
            auto dim = brush(rgb(L"disabled", dark ? L"#858585" : L"#999999"));
            auto hint = brush(rgb(L"subtext", dark ? L"#C7C7C7" : L"#535353"));
            auto check = brush(rgb(L"check", text.c_str()));
            view.text = brush(text);
            view.hoverText = brush(hoverText);
            view.hint = hint;
            auto symbol = brush(icon);
            double rounding = m.GetNamedNumber(L"radius", 8);
            auto radius = mux::CornerRadiusHelper::FromUniformRadius(rounding);
            view.frame.Background(surface(L"bg", bg));
            if (glass)
            {
                // (Mostly what is behind it: the clearer, the less of a shade.)
                auto c = ArgbColor(bg);
                c.A = static_cast<uint8_t>(110 - 60 * std::clamp(m.GetNamedNumber(L"clear", 0.5), 0.0, 1.0) + (paletteBackground ? 60 : 0));
                view.frame.Background(mux::Media::SolidColorBrush(c));
                highlight = brush(hover);
                pressed = brush(hover);
            }
            view.frame.CornerRadius(radius);
            if (view.frost)
            {
                view.frost.CornerRadius(radius);
                view.frost.Opacity(blur ? 1.0 : 0.0);
            }
            view.frame.BorderBrush(glass && colors.GetNamedString(L"border", L"").empty() ? mux::Media::SolidColorBrush({ 0x59, 255, 255, 255 }) : brush(rgb(L"border", dark ? L"#555555" : L"#CECECE")));
            view.frame.BorderThickness(mux::ThicknessHelper::FromUniformLength(m.GetNamedNumber(L"borderW", 1)));
            view.frame.Padding(mux::ThicknessHelper::FromUniformLength((glass ? 1 : 3) + m.GetNamedNumber(L"padding", 0)));
            // A short, soft shadow below the menu keeps the translucent part of the preview clear.
            double inset = std::max(6.0, rounding);
            view.shadow.Margin(mux::ThicknessHelper::FromLengths(inset, 0, inset, -8));
            view.shadow.Visibility(m.GetNamedBoolean(L"shadow", true) ? mux::Visibility::Visible : mux::Visibility::Collapsed);
            view.rule.Background(surface(L"separator", rgb(L"separator", dark ? L"#505050" : L"#D8D8D8")));
            view.rule.Margin(glass ? mux::ThicknessHelper::FromLengths(10, 5, 10, 5) : mux::ThicknessHelper::FromLengths(5, 3, 5, 3));

            auto rowRadius = mux::CornerRadiusHelper::FromUniformRadius(m.GetNamedNumber(L"itemRadius", 4));
            auto font = m.GetNamedString(L"font", L"");
            mux::Media::FontFamily family(!font.empty() ? font : glass ? winrt::hstring(dbx::GlassFont()) : winrt::hstring(L"Segoe UI"));
            auto fs = m.GetNamedNumber(L"fontSize", 14);
            auto icons = m.GetNamedBoolean(L"icons", true) ? mux::Visibility::Visible : mux::Visibility::Collapsed;
            for (size_t i = 0; i < std::size(view.rows); ++i)
            {
                auto const& row = view.rows[i];
                row.frame.Height(m.GetNamedNumber(L"itemHeight", 32));
                row.hover.CornerRadius(rowRadius);
                row.pressed.CornerRadius(rowRadius);
                row.hover.Background(highlight);
                row.pressed.Background(pressed);
                if (i == 3) row.text.Foreground(dim);
                else view.PaintHighlight(row);
                row.text.FontFamily(family);
                row.text.FontSize(fs);
                row.icon.Visibility(icons);
                // (Without its column nothing is left of the names.)
                row.in.ColumnSpacing(glass && icons == mux::Visibility::Collapsed ? 0 : 9);
                row.icon.Foreground(i == 3 ? dim : symbol);
                if (row.hint) row.hint.Foreground(i == 5 ? check : hint);
                if (row.key)
                {
                    row.key.Foreground(i == 3 ? dim : hint);
                    row.key.FontFamily(family);
                    row.key.FontSize(glass ? fs : std::max(9.0, fs - 2));
                }
            }

            std::wstring design;
            for (auto const& v : m.GetNamedArray(L"designs", JsonArray()))
            {
                auto p = v.GetObject();
                bool same = p.GetNamedBoolean(L"blur") == blur &&
                    p.GetNamedBoolean(L"shadow") == m.GetNamedBoolean(L"shadow", true);
                for (auto const& n : kMenuNumbers)
                    same &= std::fabs(p.GetNamedNumber(n.key) - m.GetNamedNumber(n.key, 0)) < 0.005;
                if (same) { design = p.GetNamedString(L"id").c_str(); break; }
            }
            if (design != view.design)
            {
                for (auto const& [id, b] : view.designs)
                    if (id == design || id == view.design) MarkTile(b, id == design);
                view.design = design;
            }
            if (g_nums.contains(L"Menu_opacity"))
            {
                g_nums[L"Menu_opacity"].enabled = blur;
                PaintNum(L"Menu_opacity");
            }
        }

        void WireMenus(mux::FrameworkElement const& root)
        {
            g_menuPreview.reset();
            auto sample = Find<muxc::Border>(root, L"MenuSample");
            if (!sample) return;
            g_menuPreview = std::make_unique<MenuPreview>();
            auto& view = *g_menuPreview;
            view.frame = sample;
            view.shadow = Find<muxc::Border>(root, L"MenuSampleShadow");
            view.frost = Find<muxc::Border>(root, L"MenuFrost");
            view.rule = Find<muxc::Border>(root, L"MenuSampleRule");
            for (size_t i = 0; i < std::size(view.rows); ++i)
            {
                auto n = std::to_wstring(i);
                auto& row = view.rows[i];
                row.frame = Find<muxc::Border>(root, L"MenuSampleRow" + n);
                row.hover = Find<muxc::Border>(root, L"MenuSampleHover" + n);
                row.pressed = Find<muxc::Border>(root, L"MenuSamplePress" + n);
                row.in = Find<muxc::Grid>(root, L"MenuSampleIn" + n);
                row.icon = Find<muxc::FontIcon>(root, L"MenuSampleIcon" + n);
                row.text = Find<muxc::TextBlock>(root, L"MenuSampleText" + n);
                row.hint = Find<muxc::FontIcon>(root, L"MenuSampleHint" + n);
                row.key = Find<muxc::TextBlock>(root, L"MenuSampleKey" + n);
                if (i == 3) continue; // the preview's unavailable entry
                auto state = [i](auto const& sender, bool over, bool pressed)
                {
                    if (!g_menuPreview) return;
                    auto& preview = *g_menuPreview;
                    auto& row = preview.rows[i];
                    if (row.frame != sender || (!over && preview.active != &row)) return;
                    auto previous = std::exchange(preview.active, over ? &row : nullptr);
                    preview.pressing = pressed;
                    if (previous && previous != preview.active) preview.PaintHighlight(*previous);
                    if (preview.active) preview.PaintHighlight(*preview.active);
                };
                row.frame.PointerEntered([state](auto&& s, auto&&) { state(s, true, false); });
                row.frame.PointerExited([state](auto&& s, auto&&) { state(s, false, false); });
                row.frame.PointerPressed([state](auto&& s, auto&&) { state(s, true, true); });
                row.frame.PointerReleased([state](auto&& s, auto&&) { state(s, true, false); });
                row.frame.PointerCanceled([state](auto&& s, auto&&) { state(s, false, false); });
            }
            OnCombo(root, L"MenuPalette", [](std::wstring id)
            {
                if (!g.wiring && !id.empty()) Send(L"menu", 0, L"palette", JsonValue::CreateStringValue(id), false);
            });
            for (auto const& v : MenuData().GetNamedArray(L"designs", JsonArray()))
            {
                std::wstring id = v.GetObject().GetNamedString(L"id").c_str();
                if (auto b = Find<muxc::Button>(root, MenuTileName(id)))
                {
                    view.designs.emplace_back(id, b);
                    b.Click(Here([id](auto&&, auto&&) { Send(L"menu", 0, L"design", JsonValue::CreateStringValue(id), false); }));
                }
            }
            auto combo = [&](const wchar_t* name, const wchar_t* key)
            {
                OnCombo(root, name, [key](std::wstring v)
                {
                    if (g.wiring) return;
                    auto value = JsonValue::CreateStringValue(v);
                    MenuData().SetNamedValue(key, value);
                    Send(L"menu", 0, key, value);
                    if (wcscmp(key, L"font") == 0) PaintMenu();
                });
            };
            combo(L"MenuAccent", L"accent");
            combo(L"MenuDarkFlavor", L"darkFlavor");
            combo(L"MenuFont", L"font");
            for (auto role : kMenuRoles)
                WireColor(root, std::wstring(L"MenuColor_") + role,
                    [] { return MenuData().GetNamedObject(L"colors", JsonObject()); }, role, [role](std::wstring v)
                    {
                        Send(L"menu", 0, role, JsonValue::CreateStringValue(v));
                        PaintMenu();
                    },
                    [role] { return std::wstring(MenuPaletteRoles(MenuData()).GetNamedString(role, L"").c_str()); });

            WireColor(root, L"MenuIconAccent", [] { return MenuData(); }, L"iconAccent", [](std::wstring v)
                {
                    MenuData().SetNamedValue(L"iconAccent", JsonValue::CreateStringValue(v));
                    Send(L"menu", 0, L"iconAccent", JsonValue::CreateStringValue(v));
                });

            for (auto const& n : kMenuNumbers)
            {
                bool opacity = wcscmp(n.key, L"opacity") == 0;
                OnSlider(root, std::wstring(L"Menu_") + n.key, [key = n.key, opacity](double v)
                {
                    auto value = JsonValue::CreateNumberValue(opacity ? 1.0 - v / 100.0 : v);
                    MenuData().SetNamedValue(key, value);
                    Send(L"menu", 0, key, value);
                    PaintMenu();
                });
            }
            auto flag = [&](const wchar_t* name, const wchar_t* key)
            {
                OnToggle(root, name, L"menu", key);
                if (auto t = Find<muxc::ToggleSwitch>(root, name))
                    t.Toggled(Here([key](auto&& sender, auto&&)
                    {
                        if (g.wiring) return;
                        MenuData().SetNamedValue(key, JsonValue::CreateBooleanValue(sender.template as<muxc::ToggleSwitch>().IsOn()));
                        PaintMenu();
                    }));
            };
            OnSlider(root, L"MenuFrostiness", [](double v) { Send(L"menu", 0, L"clear", JsonValue::CreateNumberValue(1 - v / 100)); });
            flag(L"MenuInstantOpen", L"instantOpen");
            flag(L"MenuIcons", L"icons");
            flag(L"MenuBlur", L"blur");
            flag(L"MenuShadow", L"shadow");
            OnConfirm(root, L"MenuReset", L"askResetMenu", nullptr, L"okReset", L"undoneMenu", [] { Send(L"menu", 0, L"reset", JsonValue::CreateBooleanValue(true), false); });
            PaintMenu();
        }

        // What it was is offered back on the Undo bar.
        void SendStyle(const wchar_t* key, const wchar_t* to)
        {
            FlushWaiting();
            g_undoKey = L"undoneStyle";
            g_undoIn = g_cur;
            Send(L"style", 0, key, JsonValue::CreateStringValue(to), false);
        }

        // The style in use has the frame: Glass once all of it is.
        void PaintStyle(mux::FrameworkElement const& root)
        {
            if (!root || !g.data) return;
            auto st = g.data.GetNamedObject(L"deskStyle", JsonObject());
            int on = 0;
            for (auto const& part : kStyleParts) on += st.GetNamedBoolean(part.key, false);
            for (auto id : kDeskStyles)
                if (auto b = Find<muxc::Button>(root, std::wstring(L"DeskStyle_") + id))
                    MarkTile(b, std::wstring_view(id) == L"glass" ? on == (int)std::size(kStyleParts) : !on);
        }

        void WireStyle(mux::FrameworkElement const& root)
        {
            PaintStyle(root);
            for (auto id : kDeskStyles)
                if (auto b = Find<muxc::Button>(root, std::wstring(L"DeskStyle_") + id)) b.Click(Here([id](auto&&, auto&&) { SendStyle(L"all", id); }));
            for (auto const& part : kStyleParts)
                if (auto t = Find<muxc::ToggleSwitch>(root, std::wstring(L"DeskPart_") + part.key))
                    t.Toggled(Here([key = part.key](auto&& sender, auto&&)
                    {
                        if (!g.wiring) SendStyle(key, sender.template as<muxc::ToggleSwitch>().IsOn() ? L"glass" : L"windows");
                    }));
            OnCombo(root, L"DeskTone", [](std::wstring v) { Send(L"style", 0, L"tone", JsonValue::CreateStringValue(v)); });
            OnSlider(root, L"DeskFrost", [](double v) { Send(L"style", 0, L"frost", JsonValue::CreateNumberValue(v / 100)); });
        }

        // Repaint the sample in place. No XAML parsing on the slider path.
        void PaintBoxSample()
        {
            if (!g.data || g.page != L"look") return;
            auto root = g.lookRoot.get();
            if (!root) return;
            auto lk = g.data.GetNamedObject(L"look", JsonObject()), def = g.data.GetNamedObject(L"default", JsonObject());
            auto tabData = g.data.GetNamedObject(L"tabs", JsonObject());
            auto tabs = tabData.GetNamedString(L"style", L"windows");
            auto bar = lk.GetNamedString(L"titleBar", L"page");
            std::wstring bg = def.GetNamedString(L"color", L"").c_str(), fg = def.GetNamedString(L"title", L"").c_str();
            std::wstring accent = lk.GetNamedString(L"tabAccent", L"").c_str(), outline = lk.GetNamedString(L"outline", L"").c_str();
            if (!IsHex(bg)) bg = lk.GetNamedBoolean(L"light", false) ? L"#F3F3F3" : L"#202020";
            auto c = ArgbColor(bg);
            double alpha = def.GetNamedNumber(L"opacity", 0.6);
            bool light = alpha >= 0.35 && c.R * 0.2126 + c.G * 0.7152 + c.B * 0.0722 > 153;
            if (!IsHex(fg)) fg = light ? L"#191919" : L"#FFFFFF";
            bool colored = IsHex(accent);
            // (A tab's line has Windows' shade of it for dark or light, as on the desktop.)
            std::wstring lineRgb = accent;
            if (!colored)
            {
                accent = L"#" + AccentRgb();
                using Type = winrt::Windows::UI::ViewManagement::UIColorType;
                auto s = winrt::Windows::UI::ViewManagement::UISettings().GetColorValue(light ? Type::AccentDark1 : Type::AccentLight2);
                wchar_t hex[16]; swprintf_s(hex, L"#%02X%02X%02X", s.R, s.G, s.B); lineRgb = hex;
            }
            auto brush = [](std::wstring const& hex) { return mux::Media::SolidColorBrush(ArgbColor(hex)); };
            std::wstring edge = outline == L"accent" ? accent : outline == L"box" ? bg : outline == L"black" ? L"#000000" :
                                outline == L"white" ? L"#FFFFFF" : IsHex(outline) ? outline : L"#66757575";
            double width = outline == L"none" ? 0 : lk.GetNamedNumber(L"outlineW", 1);
            double radius = lk.GetNamedNumber(L"radius", 8), size = lk.GetNamedNumber(L"titleSize", 12);
            auto clear = brush(L"#00000000");
            const bool own = IsHex(def.GetNamedString(L"color", L"").c_str()), flat = tabs == L"underline", round = tabs == L"glass";
            auto band = bar == L"clear" || (round && bar == L"page") ? clear : bar == L"solid" ? brush(Argb(0.85, bg.c_str() + 1)) :
                        bar == L"band" ? brush(Argb(lk.GetNamedNumber(L"band", 0.22) * (light ? 0.45 : 1.0), L"000000")) :
                        own && !flat ? brush(Argb(light ? 0.07 : 0.16, L"000000")) : clear;
            // The page under the title, a little lighter (a box with a color keeps that), and its line.
            bool page = bar == L"page" && !round;
            auto layer = page && !own ? brush(Argb(light ? 0.50 : 0.036, L"FFFFFF")) : clear;
            auto line1 = page && !flat ? brush(Argb(light ? 0.059 : 0.16, L"000000")) : clear;
            bool compact = lk.GetNamedBoolean(L"compact", false), fill = tabData.GetNamedBoolean(L"fill", false), pill = bar == L"clear" || round;
            double high = std::round(size + (compact ? 20 : 28));
            auto glass = brush(Argb(alpha, bg.c_str() + 1));
            // (Windows' own blur in a window has one strength: less of it shows for less.)
            double frost = std::clamp(def.GetNamedNumber(L"blur", 60) / 24, 0.0, 1.0);
            auto border = brush(edge), text = brush(fg);
            for (int i = 0; i < 2; ++i)
            {
                auto n = std::to_wstring(i);
                if (auto b = Find<muxc::Border>(root, L"SampleBox" + n))
                {
                    b.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(radius));
                    b.BorderThickness(mux::ThicknessHelper::FromUniformLength(width));
                    b.BorderBrush(border);
                    b.Background(glass);
                }
                if (auto f = Find<muxc::Border>(root, L"SampleFrost" + n))
                {
                    f.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(radius));
                    f.Opacity(frost);
                }
                for (int j = 0; j < 3; j++)
                    if (auto t = Find<muxc::TextBlock>(root, L"SampleName" + n + std::to_wstring(j))) t.Foreground(text);
                bool shown = lk.GetNamedBoolean(L"buttonsAlways", true), more = lk.GetNamedBoolean(L"titleButtons", false);
                if (auto buttons = Find<muxc::TextBlock>(root, L"SampleButtons" + n))
                {
                    buttons.Foreground(text);
                    buttons.Visibility(shown ? mux::Visibility::Visible : mux::Visibility::Collapsed);
                    std::wstring marks = more ? L"\uE721  \uE70E  \uE712" : L"\uE721";
                    buttons.Text(winrt::hstring(i ? marks : marks + L"  \uE710"));
                }
                if (auto plus = i ? Find<muxc::TextBlock>(root, L"SamplePlus") : nullptr)
                {
                    plus.Foreground(text);
                    plus.Visibility(shown ? mux::Visibility::Visible : mux::Visibility::Collapsed);
                }
                double r = std::max(0.0, radius - width);
                if (auto h = Find<muxc::Grid>(root, L"SampleBand" + n)) h.Height(high);
                if (auto p = Find<muxc::Border>(root, L"SamplePage" + n))
                {
                    p.Background(layer);
                    p.CornerRadius({ 0, 0, r, r });
                }
                double foot = i && !flat && !pill ? std::min(radius, 4.0) : 0;
                auto part = [&](const wchar_t* name, mux::CornerRadius corners)
                {
                    auto s = Find<muxc::Border>(root, name);
                    if (!s) return;
                    s.Background(i && flat && page ? layer : band);
                    s.CornerRadius(corners);
                    s.BorderBrush(i ? line1 : page ? brush(Argb(light ? 0.059 : 0.16, L"000000")) : clear);
                    s.BorderThickness({ 0, 0, 0, page && !(i && flat) ? 1.0 : 0.0 });
                };
                if (!i) part(L"SampleSegS", { r, r, 0, 0 });
                else
                {
                    part(L"SampleSegA", { r, 0, foot, 0 });
                    part(L"SampleSegB", { 0, r, 0, foot });
                }
            }
            auto family = lk.GetNamedString(L"titleFont", L""), weight = lk.GetNamedString(L"titleWeight", L"semibold");
            auto font = mux::Media::FontFamily(family.empty() ? winrt::hstring(L"Segoe UI") : family);
            for (auto name : { L"SampleSingle", L"SampleActive", L"SampleOther" })
                if (auto t = Find<muxc::TextBlock>(root, name))
                {
                    t.FontFamily(font);
                    t.FontSize(size);
                    t.Foreground(text);
                    int w = weight == L"light" ? 300 : weight == L"bold" ? 700 : weight == L"normal" ? 400 : 600;
                    bool other = std::wstring_view(name) == L"SampleOther", single = std::wstring_view(name) == L"SampleSingle";
                    // (Underlined: larger letters, none heavier.)
                    if (!single && flat) { t.FontSize(size + 2); w = std::min(w, 400); }
                    else if (other) w = w >= 600 ? 400 : 300;
                    t.FontWeight({ (uint16_t)w });
                    if (other) t.Opacity(flat ? 1.0 : 0.77);
                    if (!single) t.Margin(flat ? mux::Thickness{ other ? 12.0 : 8.0, 0, 12, 2 } : mux::Thickness{ 9, 0, 9, 0 });
                    if (single) t.HorizontalAlignment(lk.GetNamedString(L"align", L"left") == L"left" ? mux::HorizontalAlignment::Left : mux::HorizontalAlignment::Center);
                }
            const double top = compact ? 4 : 8, pillTop = compact ? 4 : 6;
            if (auto t = Find<muxc::Border>(root, L"SampleFill"))
            {
                t.Margin({ 0, flat ? 0.0 : pill ? pillTop : top, 0, pill && !flat ? pillTop : 0.0 });
                t.Background(flat ? clear : colored ? brush(Argb(0.24, accent.c_str() + 1)) : pill ? brush(Argb(light ? 0.70 : round ? 0.19 : 0.075, L"FFFFFF")) : layer);
                double at = round ? std::max(0.0, high / 2 - pillTop) : std::min(radius, pill ? 6.0 : 8.0);
                t.CornerRadius(pill ? mux::CornerRadius{ at, at, at, at } : mux::CornerRadius{ at, at, 0, 0 });
                t.BorderBrush(page || (pill && !round) ? brush(Argb(light ? 0.059 : 0.16, L"000000")) : clear);
                t.BorderThickness(flat ? mux::Thickness{ 0, 0, 0, 0 } : mux::Thickness{ 1, 1, 1, pill ? 1.0 : 0.0 });
            }
            // Around the tab, where the title has its color too: the tab's place up to its top.
            if (auto t = Find<muxc::Border>(root, L"SampleUnderTab"))
            {
                t.Background(flat && page ? layer : band);
                t.VerticalAlignment(flat ? mux::VerticalAlignment::Stretch : mux::VerticalAlignment::Top);
                t.Height(flat || pill ? std::numeric_limits<double>::quiet_NaN() : top);
            }
            for (auto name : { L"SampleFootA", L"SampleFootB" })
                if (auto t = Find<mux::Shapes::Path>(root, name))
                {
                    t.Fill(layer);
                    t.Visibility(flat || pill || radius < 1 ? mux::Visibility::Collapsed : mux::Visibility::Visible);
                }
            if (auto t = Find<muxc::Border>(root, L"SampleIndicator"))
            {
                t.Background(flat ? brush(lineRgb) : clear);
                t.Margin({ 0, 0, 0, compact ? 2.0 : 4.0 });
            }
            if (auto t = Find<muxc::Grid>(root, L"SampleBand1"); t && t.ColumnDefinitions().Size() > 1)
                t.ColumnDefinitions().GetAt(1).Width(fill ? mux::GridLength{ 1, mux::GridUnitType::Star } : mux::GridLength{ 1, mux::GridUnitType::Auto });
            if (auto t = Find<muxc::StackPanel>(root, L"SampleOthers"))
                t.HorizontalAlignment(fill ? mux::HorizontalAlignment::Center : mux::HorizontalAlignment::Left);
            for (auto choice : kTabChoices)
                if (auto b = Find<muxc::Button>(root, std::wstring(L"TabPick_") + choice.id)) MarkTile(b, tabs == choice.id);
        }

        void PaintPresets(bool none = false)
        {
            PaintBoxSample();
            std::wstring cur = none ? L"" : g.data.GetNamedObject(L"look", JsonObject()).GetNamedString(L"preset", L"").c_str();
            if (g.page == L"welcome" && !g.setup.preset.empty()) cur = g.setup.preset;
            // (Only the frame that moved: the buttons' Tag says which one has it.)
            for (auto const& [id, b] : g_presets)
            {
                bool on = id == cur, was = winrt::unbox_value_or<bool>(b.Tag(), false);
                if (on == was && b.BorderBrush()) continue;
                b.Tag(winrt::box_value(on));
                MarkTile(b, on);
            }
        }

        void BringToTop(mux::UIElement const& e);
        void SwitchPage();
        void OpenFace(const std::wstring& tag, long long box = 0, std::wstring find = {});
        void WireRuleCards(mux::FrameworkElement const& root);
        std::wstring FaceSizeFile();

        // The page left for another one, kept for going back (a new visit ends the way forward).
        void NoteVisit(const std::wstring& to)
        {
            if (to == g.page || g.historyMove) return;
            g.back.push_back(g.page);
            if (g.back.size() > 50) g.back.erase(g.back.begin());
            g.forward.clear();
        }

        void ClearStaleNavHighlight(muxc::NavigationView const& nav, const std::wstring& previous)
        {
            auto selected = nav.SelectedItem().try_as<muxc::NavigationViewItem>();
            if (!selected) return;

            POINT cursor{};
            bool pointer = GetCursorPos(&cursor) && ScreenToClient(g.hwnd, &cursor);
            auto root = nav.XamlRoot();
            double scale = root ? root.RasterizationScale() : 1.0;
            auto clear = [&](muxc::NavigationViewItem const& item)
            {
                if (!item || item == selected) return;
                bool stale = item.IsSelected();
                if (stale) item.IsSelected(false);
                if (!stale && winrt::unbox_value_or<winrt::hstring>(item.Tag(), L"") != previous) return;
                if (pointer && item.XamlRoot())
                {
                    auto b = item.TransformToVisual(nullptr).TransformBounds({ 0, 0, (float)item.ActualWidth(), (float)item.ActualHeight() });
                    double x = cursor.x / scale, y = cursor.y / scale;
                    if (x >= b.X && x < b.X + b.Width && y >= b.Y && y < b.Y + b.Height) return;
                }
                // A nested item can retain WinUI's pointer state after selection moves away.
                if (auto presenter = FindNamed(item, L"NavigationViewItemPresenter").try_as<muxc::Primitives::NavigationViewItemPresenter>())
                    mux::VisualStateManager::GoToState(presenter, L"Normal", false);
            };
            for (auto const& o : nav.MenuItems())
                if (auto item = o.try_as<muxc::NavigationViewItem>())
                {
                    clear(item);
                    for (auto const& child : item.MenuItems()) clear(child.try_as<muxc::NavigationViewItem>());
                }
            for (auto const& o : nav.FooterMenuItems()) clear(o.try_as<muxc::NavigationViewItem>());
        }

        // Open a page from inside a page (a Home tile): select its navigation entry, which
        // switches the page; an entry under the closed Look group: build the window anew.
        void GoTo(const std::wstring& want)
        {
            if (g_cur != SettingsState() && !IsFace(want)) { OpenFace(want); return; }
            const std::wstring tag = CanonPage(want);
            NoteVisit(tag);
            g.page = tag;
            auto root = g.window ? g.window.Content().try_as<mux::FrameworkElement>() : mux::FrameworkElement{ nullptr };
            auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr };
            for (auto const& p : kPages)
                if (tag == p.tag && p.group) g.openGroups.insert(p.group);
            // (Also a page at the bottom of the pane or in a group, its group opened: switched as
            // any other, sliding in. Built anew, it came without its animation.)
            auto is = [&](muxc::NavigationViewItem const& it) { return it && winrt::unbox_value_or<winrt::hstring>(it.Tag(), L"") == tag; };
            auto select = [&](muxc::NavigationViewItem const& it, muxc::NavigationViewItem const& group)
            {
                if (group && !group.IsExpanded()) group.IsExpanded(true);
                nav.SelectedItem(it);
            };
            if (nav)
            {
                for (auto const& o : nav.MenuItems())
                    if (auto it = o.try_as<muxc::NavigationViewItem>())
                    {
                        if (is(it)) { select(it, nullptr); return; }
                        for (auto const& c : it.MenuItems())
                            if (auto child = c.try_as<muxc::NavigationViewItem>(); is(child)) { select(child, it); return; }
                    }
                for (auto const& o : nav.FooterMenuItems())
                    if (auto it = o.try_as<muxc::NavigationViewItem>(); is(it)) { select(it, nullptr); return; }
            }
            if (g.window) g.window.DispatcherQueue().TryEnqueue(Here([] { Guarded(L"a page", [] { Build(); }); }));
        }

        // Back to the page before (or forward again): the page is opened as its navigation
        // entry would open it, without being noted as a new visit.
        void MoveInHistory(bool backward)
        {
            if (IsFace(g.page)) return;
            auto& from = backward ? g.back : g.forward;
            auto& to = backward ? g.forward : g.back;
            if (from.empty() || !g.window) return;
            std::wstring tag = from.back();
            from.pop_back();
            to.push_back(g.page);
            g.historyMove = true;
            GoTo(tag);
            g.historyMove = false;
        }

        // The mouse's back and forward buttons anywhere in the window (also over controls that
        // handle the press themselves), Alt+Left / Alt+Right and the keyboard's Back key.
        void WireHistory(mux::FrameworkElement const& root)
        {
            root.AddHandler(mux::UIElement::PointerPressedEvent(), winrt::box_value(mux::Input::PointerEventHandler(
                [root = winrt::make_weak(root)](auto&&, mux::Input::PointerRoutedEventArgs const& e)
                {
                    auto r = root.get();
                    if (!r) return;
                    auto p = e.GetCurrentPoint(r).Properties();
                    if (p.IsXButton1Pressed()) { e.Handled(true); MoveInHistory(true); }
                    else if (p.IsXButton2Pressed()) { e.Handled(true); MoveInHistory(false); }
                })), true);
            using winrt::Windows::System::VirtualKey;
            using winrt::Windows::System::VirtualKeyModifiers;
            auto key = [&](VirtualKey k, VirtualKeyModifiers m, bool backward)
            {
                mux::Input::KeyboardAccelerator a;
                a.Key(k);
                a.Modifiers(m);
                a.Invoked([backward](auto&&, mux::Input::KeyboardAcceleratorInvokedEventArgs const& e) { e.Handled(true); MoveInHistory(backward); });
                root.KeyboardAccelerators().Append(a);
            };
            root.KeyboardAcceleratorPlacementMode(mux::Input::KeyboardAcceleratorPlacementMode::Hidden);
            key(VirtualKey::Left, VirtualKeyModifiers::Menu, true);
            key(VirtualKey::Right, VirtualKeyModifiers::Menu, false);
            key(VirtualKey::GoBack, VirtualKeyModifiers::None, true);
            key(VirtualKey::GoForward, VirtualKeyModifiers::None, false);
        }

        // ------------------------------------------------------------ finding a setting

        std::wstring Lower(std::wstring s)
        {
            if (!s.empty()) CharLowerBuffW(s.data(), (DWORD)s.size());
            return s;
        }

        const wchar_t* PageTitleKey(const std::wstring& tag)
        {
            for (auto const& p : kPages)
                if (tag == p.tag) return p.title;
            return L"";
        }

        // Every page's cards and headings (Home's tiles only lead to pages: left out).
        void BuildIndex()
        {
            auto savedNums = g_nums;
            g.index.clear();
            g.indexing = true;
            for (auto const& p : kPages)
            {
                if (std::wstring(p.tag) == L"home" || IsFace(p.tag)) continue;
                g.indexPage = p.tag;
                g.index.push_back({ p.tag, Unesc(Str(p.title)), L"", true });
                // (The settings of one page are not found, then; the others' are.)
                Guarded(p.tag, [&] { p.build(); });
            }
            g.indexing = false;
            g_nums = std::move(savedNums);
        }

        // What a suggestion says: the setting, and its page after it.
        std::wstring Label(const State::Entry& e)
        {
            if (e.isPage) return e.title;
            auto context = e.widget.empty() || e.widget == e.title ? L"" : e.widget + L"  ·  ";
            return e.title + L"  ·  " + context + Unesc(Str(PageTitleKey(e.page)));
        }

        // Settings whose words have all of the query's words in them (names first, then pages,
        // then descriptions), at most 12, each once.
        std::vector<State::Entry> Search(const std::wstring& query)
        {
            std::vector<std::wstring> words;
            {
                std::wstring q = Lower(query), w;
                for (wchar_t c : q + L" ")
                    if (iswspace(c)) { if (!w.empty()) words.push_back(w); w.clear(); }
                    else w += c;
            }
            std::vector<State::Entry> out;
            if (words.empty()) return out;
            if (g.index.empty()) BuildIndex();
            std::vector<std::pair<int, size_t>> ranked;
            for (size_t i = 0; i < g.index.size(); i++)
            {
                auto const& e = g.index[i];
                std::wstring title = Lower(e.title), all = title + L" " + Lower(e.widget) + L" " + Lower(e.desc) + L" " + Lower(Unesc(Str(PageTitleKey(e.page))));
                bool every = std::all_of(words.begin(), words.end(), [&](auto const& w) { return all.find(w) != std::wstring::npos; });
                if (!every) continue;
                bool inTitle = std::all_of(words.begin(), words.end(), [&](auto const& w) { return title.find(w) != std::wstring::npos; });
                int rank = title.rfind(words[0], 0) == 0 ? 0 : inTitle ? 1 : e.isPage ? 2 : 3;
                ranked.push_back({ rank, i });
            }
            std::stable_sort(ranked.begin(), ranked.end(), [](auto const& a, auto const& b) { return a.first < b.first; });
            std::set<std::wstring> seen;
            for (auto const& [rank, i] : ranked)
            {
                auto const& e = g.index[i];
                if (e.title.empty() || !seen.insert(e.page + L"|" + e.widget + L"|" + e.title).second) continue;
                out.push_back(e);
                if (out.size() == 12) break;
            }
            return out;
        }

        muxc::TextBlock FindText(mux::DependencyObject const& o, const std::wstring& text)
        {
            if (auto t = o.try_as<muxc::TextBlock>(); t && t.Text() == text) return t;
            int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
            for (int i = 0; i < n; i++)
                if (auto t = FindText(mux::Media::VisualTreeHelper::GetChild(o, i), text)) return t;
            return nullptr;
        }

        // A card outlined for a moment gets its own border back.
        void EndFlash()
        {
            if (g.flashTimer) g.flashTimer.Stop();
            auto end = std::exchange(g.flashEnd, nullptr);
            if (end) Guarded(L"a card's border", end);
        }

        void FillGroup(muxc::Expander const& ex);

        // The card being looked for, once its page is there: brought into view and outlined in
        // the accent color for a moment. False while the page is not there yet.
        bool ShowFound()
        {
            if (g.findTitle.empty()) return true;
            if (!g.window || g.builtPage != g.page) return false;
            auto root = g.window.Content().try_as<mux::FrameworkElement>();
            auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr };
            auto page = nav ? nav.Content().try_as<mux::FrameworkElement>() : mux::FrameworkElement{ nullptr };
            auto body = page ? Find<mux::FrameworkElement>(page, L"PageBody") : mux::FrameworkElement{ nullptr };
            mux::DependencyObject scope = body;
            if (body && !g.findGroup.empty())
            {
                if (auto ex = Find<muxc::Expander>(body, g.findGroup))
                {
                    if (!ex.IsExpanded())
                    {
                        ex.IsExpanded(true);
                        FillGroup(ex);
                        return false;
                    }
                    scope = ex.Content().try_as<mux::DependencyObject>();
                }
            }
            auto text = scope ? FindText(scope, g.findTitle) : muxc::TextBlock{ nullptr };
            if (!text) return false;
            g.findTitle.clear();
            g.findGroup.clear();
            // Its card: the Border around it (a heading has none).
            muxc::Border card{ nullptr };
            for (mux::DependencyObject o = mux::Media::VisualTreeHelper::GetParent(text); o && o != body; o = mux::Media::VisualTreeHelper::GetParent(o))
                if ((card = o.try_as<muxc::Border>())) break;
            mux::UIElement target = card ? card.as<mux::UIElement>() : text.as<mux::UIElement>();
            mux::BringIntoViewOptions opt;
            opt.AnimationDesired(true);
            opt.VerticalAlignmentRatio(0.3);
            target.StartBringIntoView(opt);
            if (card)
            {
                auto accent = winrt::Windows::UI::ViewManagement::UISettings().GetColorValue(winrt::Windows::UI::ViewManagement::UIColorType::Accent);
                // (One outlined just before gets its own border back first: this may be it.)
                EndFlash();
                g.flashEnd = [weak = winrt::weak_ref<muxc::Border>(card), brush = card.BorderBrush(), thick = card.BorderThickness()]
                {
                    if (auto c = weak.get()) { c.BorderBrush(brush); c.BorderThickness(thick); }
                };
                g.flashTimer = g.window.DispatcherQueue().CreateTimer();
                g.flashTimer.Interval(std::chrono::milliseconds(1800));
                g.flashTimer.IsRepeating(false);
                g.flashTimer.Tick(Here([](auto&&, auto&&) { EndFlash(); }));
                card.BorderBrush(mux::Media::SolidColorBrush(accent));
                card.BorderThickness(mux::ThicknessHelper::FromUniformLength(2));
                g.flashTimer.Start();
            }
            return true;
        }

        void ExpandForSearch(const std::wstring& group)
        {
            if (group.empty()) return;
            long long id = 0;
            if (swscanf_s(group.c_str(), L"Box%lldExp", &id) == 1) g.expanded.insert(id);
            else g.lookGroups.insert(group);
        }

        // A suggestion chosen: its page, then its card.
        void OpenFound(const State::Entry& e)
        {
            Log(L"settings: found '%s' on %s", e.title.c_str(), e.page.c_str());
            if (!e.widget.empty())
            {
                long long id = 0;
                if (swscanf_s(e.group.c_str(), L"W%lld", &id) == 1)
                {
                    OpenFace(L"widgetsettings", id, e.title == e.widget ? L"" : e.title);
                    return;
                }
            }
            g.findTitle = e.isPage ? L"" : e.title;
            g.findGroup = e.isPage ? L"" : e.group;
            g.findTries = 0;
            ExpandForSearch(g.findGroup);
            if (e.page != g.builtPage) GoTo(e.page);
            if (g.findTitle.empty() || ShowFound()) return;
            if (!g.findTimer)
            {
                g.findTimer = g.window.DispatcherQueue().CreateTimer();
                g.findTimer.Interval(std::chrono::milliseconds(80));
                g.findTimer.Tick(Here([](auto&&, auto&&)
                {
                    // (The page fades in over a moment; given up after a few seconds.)
                    bool found = false;
                    Guarded(L"finding a card", [&] { found = ShowFound(); });
                    if (found || ++g.findTries > 50) { g.findTimer.Stop(); g.findTitle.clear(); g.findGroup.clear(); }
                }));
            }
            g.findTimer.Start();
        }

        bool PaneKeptClosed()
        {
            auto f = FaceSizeFile();
            return !f.empty() && GetPrivateProfileIntW(L"pane", L"closed", 0, f.c_str()) != 0;
        }
        void KeepPaneClosed(bool closed)
        {
            if (g.wiring) return;
            auto f = FaceSizeFile();
            if (!f.empty()) WritePrivateProfileStringW(L"pane", L"closed", closed ? L"1" : L"0", f.c_str());
        }

        void FindPassthrough()
        {
            if (!g.window) return;
            auto root = g.window.Content().try_as<mux::FrameworkElement>();
            auto f = root ? Find<mux::FrameworkElement>(root, L"Find") : mux::FrameworkElement{ nullptr };
            if (!f || !f.XamlRoot() || f.ActualWidth() <= 0) return;
            auto b = f.TransformToVisual(nullptr).TransformBounds({ 0, 0, (float)f.ActualWidth(), (float)f.ActualHeight() });
            double s = f.XamlRoot().RasterizationScale();
            winrt::Windows::Graphics::RectInt32 r{ (int32_t)std::floor(b.X * s), (int32_t)std::floor(b.Y * s), (int32_t)std::ceil(b.Width * s), (int32_t)std::ceil(b.Height * s) };
            winrt::Microsoft::UI::Input::InputNonClientPointerSource::GetForWindowId(g.window.AppWindow().Id())
                .SetRegionRects(winrt::Microsoft::UI::Input::NonClientRegionKind::Passthrough, { r });
        }

        void WireFind(mux::FrameworkElement const& root)
        {
            auto f = Find<muxc::AutoSuggestBox>(root, L"Find");
            if (!f) return;
            f.SizeChanged(Here([](auto&&, auto&&) { Guarded(L"the search field", [] { FindPassthrough(); }); }));
            f.Loaded(Here([](auto&&, auto&&) { Guarded(L"the search field", [] { FindPassthrough(); }); }));
            // (Centered: a wider window moves it without changing its size, and the old place
            // would stay a dead spot on the title bar.)
            root.SizeChanged(Here([](auto&&, auto&&) { Guarded(L"the search field", [] { FindPassthrough(); }); }));
            mux::Input::KeyboardAccelerator ctrlF;
            ctrlF.Key(winrt::Windows::System::VirtualKey::F);
            ctrlF.Modifiers(winrt::Windows::System::VirtualKeyModifiers::Control);
            ctrlF.Invoked([weak = winrt::make_weak(f)](auto&&, mux::Input::KeyboardAcceleratorInvokedEventArgs const& e)
                {
                    if (auto s = weak.get()) { s.Focus(mux::FocusState::Keyboard); e.Handled(true); }
                });
            root.KeyboardAccelerators().Append(ctrlF);
            root.KeyboardAcceleratorPlacementMode(mux::Input::KeyboardAcceleratorPlacementMode::Hidden);
            f.TextChanged(Here([](muxc::AutoSuggestBox const& s, muxc::AutoSuggestBoxTextChangedEventArgs const& e)
            {
                if (e.Reason() != muxc::AutoSuggestionBoxTextChangeReason::UserInput) return;
                g.hits = Search(s.Text().c_str());
                auto items = winrt::single_threaded_vector<winrt::Windows::Foundation::IInspectable>();
                for (auto const& h : g.hits) items.Append(winrt::box_value(winrt::hstring(Label(h))));
                if (g.hits.empty() && !s.Text().empty()) items.Append(winrt::box_value(winrt::hstring(Unesc(Str(L"findNone")))));
                s.ItemsSource(items);
            }));
            f.QuerySubmitted(Here([](muxc::AutoSuggestBox const& s, muxc::AutoSuggestBoxQuerySubmittedEventArgs const& e)
            {
                int pick = g.hits.empty() ? -1 : 0;
                if (auto c = e.ChosenSuggestion())
                {
                    std::wstring t = winrt::unbox_value_or<winrt::hstring>(c, L"").c_str();
                    pick = -1;
                    for (size_t i = 0; i < g.hits.size(); i++)
                        if (Label(g.hits[i]) == t) pick = (int)i;
                }
                if (pick < 0) return;
                auto hit = g.hits[pick];
                s.Text(L"");
                s.ItemsSource(nullptr);
                OpenFound(hit);
            }));
            // Going through the suggestions with the arrow keys puts the setting's name in the box.
            f.SuggestionChosen([](muxc::AutoSuggestBox const& s, muxc::AutoSuggestBoxSuggestionChosenEventArgs const& e)
            {
                std::wstring t = winrt::unbox_value_or<winrt::hstring>(e.SelectedItem(), L"").c_str();
                for (auto const& h : g.hits)
                    if (Label(h) == t) { s.Text(winrt::hstring(h.title)); return; }
            });
        }

        // A clip's file as a file:/// URI, anything but letters, digits and -._~: escaped (a space
        // in the user's name).
        std::wstring FileUri(const std::wstring& file)
        {
            std::wstring path = file;
            std::replace(path.begin(), path.end(), L'\\', L'/');
            std::wstring u = path.rfind(L"//", 0) == 0 ? L"file:" : L"file:///";
            for (unsigned char ch : WideToUtf8(path))
            {
                if ((ch < 128 && iswalnum(ch)) || wcschr(L"-._~:/", ch)) u += ch;
                else
                {
                    wchar_t hex[4];
                    swprintf_s(hex, L"%%%02X", static_cast<unsigned int>(ch));
                    u += hex;
                }
            }
            return u;
        }

        // The feature clips (Clip.h). Each frame is shown as an image in the same kind of brush as the
        // picture over it, which is loaded at its own size too (DecodePixelWidth in Pic): both are
        // scaled the same way, and the picture, which is the clip's first frame
        // (tools/art/previews.py), and that frame look the same. (A player's own video element drew
        // its video softer than the picture and half a pixel off, so the switch showed.)

        // A clip on its element (Clip_KEY in Pic: a Border whose ImageBrush shows the frames) and
        // the picture over it (Still_KEY), which fades once the clip shows its first frame and
        // comes back when it stops. The timer is kept here: a timer nothing holds is released at
        // once and never ticks.
        // The images clips are shown in, used again from clip to clip: WinUI keeps the graphics memory
        // of one written to many times (some 25 MB) even when the image itself is gone, so with a new
        // one for each visit to a page it grew by that with every visit.
        // (Held by whoever shows one; free again when the last of them lets go.)
        using ClipImage = std::shared_ptr<mux::Media::Imaging::WriteableBitmap>;
        std::vector<ClipImage> g_clipImages;

        ClipImage TakeClipImage(int w, int h)
        {
            for (auto& o : g_clipImages)
                if (o.use_count() == 1 && o->PixelWidth() == w && o->PixelHeight() == h) return o;
            g_clipImages.push_back(std::make_shared<mux::Media::Imaging::WriteableBitmap>(w, h));
            return g_clipImages.back();
        }

        struct ClipState
        {
            bool enabled = true;
            bool want = false;
            bool revealed = false;                             // first frame of this play was shown
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer timer{ nullptr };
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer clear{ nullptr };   // see Release
            winrt::event_token clearTick{};
            winrt::weak_ref<mux::UIElement> still;
            winrt::weak_ref<mux::UIElement> player;
            std::shared_ptr<ClipPlayer> mp;
            ClipImage frames;

            void Cover(bool on)
            {
                if (auto s = still.get()) s.Opacity(on ? 1.0 : 0.0);
            }

            void Stop()
            {
                want = false;
                revealed = false;
                Guarded(L"stopping a clip", [&]
                    {
                        Cover(true);
                        if (timer) timer.Stop();
                        if (mp) mp->Pause();
                    });
            }

            // Stopped, and its player, its file and its thread let go of.
            void Release()
            {
                Stop();
                mp = nullptr;
                // Its last frame stays until the picture has faded back over it: cleared at once
                // (another tile's clip starting released this one), the tile showed bare gray
                // for the fade.
                Guarded(L"clearing a clip's frame", [&]
                {
                    if (!frames) return;
                    if (auto border = player.get().try_as<muxc::Border>())
                        if (auto brush = border.Background().try_as<mux::Media::ImageBrush>())
                        {
                            if (!clear) clear = border.DispatcherQueue().CreateTimer();
                            clear.Stop();
                            clear.Interval(std::chrono::milliseconds(400));
                            clear.IsRepeating(false);
                            if (clearTick) clear.Tick(clearTick);
                            clearTick = clear.Tick(Here([wb = winrt::make_weak(brush), old = frames](auto const& t, auto&&) mutable
                                {
                                    // The stopped timer retains its handler. Let the captured frame
                                    // go after the fade, even if the tile has already started again.
                                    auto outgoing = std::move(old);
                                    t.Stop();
                                    if (auto b = wb.get(); b && b.ImageSource() == *outgoing) b.ImageSource(nullptr);
                                }));
                            clear.Start();
                        }
                });
                frames = nullptr;
            }
        };

        // The clips with a player, the one used last at the end: only that one keeps it.
        std::vector<std::weak_ptr<ClipState>> g_clips;
        constexpr size_t kClipsKept = 1;

        void ClipUsed(std::shared_ptr<ClipState> const& st)
        {
            std::erase_if(g_clips, [&](auto const& w) { auto c = w.lock(); return !c || !c->mp || c == st; });
            g_clips.push_back(st);
            for (size_t i = 0; g_clips.size() > kClipsKept && i + 1 < g_clips.size();)
            {
                auto c = g_clips[i].lock();
                if (c && c->want) { i++; continue; }
                g_clips.erase(g_clips.begin() + i);
                if (c) c->Release();
            }
        }

        // The window closed.
        void ReleaseClips()
        {
            for (auto const& w : std::exchange(g_clips, {}))
                if (auto c = w.lock()) c->Release();
            g_clipImages.clear();
        }

        // The first frame of this play is on the element: show it and fade out the still picture
        // over it after a single 60 ms beat (no polling).
        void RevealClip(std::shared_ptr<ClipState> const& st)
        {
            st->revealed = true;
            auto p = st->player.get();
            if (!p) return;
            p.Opacity(1.0);
            if (!st->timer)
            {
                st->timer = p.DispatcherQueue().CreateTimer();
                st->timer.Interval(std::chrono::milliseconds(60));
                st->timer.IsRepeating(false);
                st->timer.Tick(Here([ws = std::weak_ptr<ClipState>(st)](winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer const& t, auto&&)
                    {
                        t.Stop();
                        auto st = ws.lock();
                        if (st && st->want && st->revealed) st->Cover(false);
                    }));
            }
            st->timer.Stop();
            st->timer.Start();
        }

        // A frame of the player is there: onto the clip's element.
        void ShowFrame(std::shared_ptr<ClipState> const& st)
        {
            auto border = st->player.get().try_as<muxc::Border>();
            auto brush = border ? border.Background().try_as<mux::Media::ImageBrush>() : nullptr;
            if (!brush || !st->mp) return;
            int w = 0, h = 0, play = 0;
            st->mp->Size(w, h);
            if (!w || !h) return;
            if (!st->frames || st->frames->PixelWidth() != w || st->frames->PixelHeight() != h) st->frames = TakeClipImage(w, h);
            auto px = st->frames->PixelBuffer();
            if (!st->mp->Take(px.data(), px.Length(), play) || play != st->mp->Played()) return;
            st->frames->Invalidate();
            if (brush.ImageSource() != *st->frames) brush.ImageSource(*st->frames);
            if (st->want && !st->revealed) RevealClip(st);
        }

        // Its player, from the beginning.
        void PlayClip(mux::FrameworkElement const& e, const std::wstring& clip, std::shared_ptr<ClipState> st)
        {
            if (!st->mp)
            {
                std::wstring file = ExeDir() + L"\\settings\\" + ArtFile(clip, e.ActualTheme() == mux::ElementTheme::Light) + L".mp4";
                if (GetFileAttributesW(file.c_str()) == INVALID_FILE_ATTRIBUTES) return st->Stop();
                // (On its thread: nothing of XAML there but the queue. The last to let go of the
                // state must be the window's thread, so only a weak one goes along.)
                st->mp = ClipPlayer::Open(file, g.hwnd, [queue = e.DispatcherQueue(), ws = std::weak_ptr<ClipState>(st)]
                    {
                        Guarded(L"asking for a clip's frame", [&]
                            {
                                queue.TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [ws]
                                    {
                                        if (auto st = ws.lock()) Guarded(L"a clip's frame", [&] { ShowFrame(st); });
                                    });
                            });
                    });
                if (!st->mp) return st->Stop();
            }
            ClipUsed(st);
            st->revealed = false;
            st->mp->Play();
        }

        // Start (or restart from the beginning) a feature's clip on its element; see WireClip.
        void StartClip(mux::FrameworkElement const& e, const std::wstring& clip, std::shared_ptr<ClipState> st)
        {
            // (Its page can come in once more as the window closes.)
            if (!g.window || !st->enabled || st->want) return;
            if (!winrt::Windows::UI::ViewManagement::UISettings().AnimationsEnabled())
            {
                static bool told = false;
                if (!told) Log(L"settings: Windows' animation effects are off: feature clips stay still");
                told = true;
                return;
            }
            st->want = true;
            st->Cover(true);
            Guarded(clip.c_str(), [&] { PlayClip(e, clip, st); });
        }

        // A feature's clip (see Pic), muted and looping under the picture, which is its first
        // frame. On a tile it plays while the pointer is on `hover` and goes when it leaves; at
        // the top of a feature's own page (`autoplay`) it plays from the start for as long as the
        // page shows. Nothing plays when Windows' animation effects are off. The player is kept
        // out of the system's media controls.
        void WireClip(mux::FrameworkElement const& root, mux::FrameworkElement const& hover, mux::FrameworkElement const& el, bool autoplay = false,
                      muxc::Control const& focus = nullptr)
        {
            if (!hover || !el) return;
            std::wstring clip = winrt::unbox_value_or<winrt::hstring>(el.Tag(), L"").c_str();
            if (clip.empty()) return;
            winrt::weak_ref<mux::FrameworkElement> weak = el;
            // Looked up from the page: the player element's own FindName searched its template
            // and found nothing, so no clip was ever wired (0.1.5 and before).
            auto still = Find<mux::UIElement>(root, L"Still_" + std::wstring(el.Name()).substr(5));
            if (!still) return;
            mux::ScalarTransition fade;
            fade.Duration(std::chrono::milliseconds(autoplay ? 260 : 160));
            still.OpacityTransition(fade);
            auto st = std::make_shared<ClipState>();
            st->still = still;
            st->player = el;
            // The two wallpaper clips start at opposite ends. Show the still
            // matching the switch, including when animations are disabled.
            if (clip == L"t_blend" || clip == L"t_blended")
            {
                auto toggle = Find<muxc::ToggleSwitch>(root, L"HomeT_blend");
                auto frame = Find<mux::FrameworkElement>(root, L"ClipG_" + clip);
                if (toggle && frame)
                {
                    auto sync = [st, frame = winrt::make_weak(frame), on = clip == L"t_blended"](bool enabled) {
                        if (auto grid = frame.get())
                        {
                            st->enabled = enabled == on;
                            if (!st->enabled) st->Stop();
                            grid.Visibility(enabled == on ? mux::Visibility::Visible : mux::Visibility::Collapsed);
                        }
                    };
                    sync(toggle.IsOn());
                    toggle.Toggled(Here([sync](auto&& sender, auto&&) { sync(sender.template as<muxc::ToggleSwitch>().IsOn()); }));
                }
            }
            auto stop = [st] { st->Stop(); };
            // Home can show many tiles. Open each video on first hover so opening Settings
            // and scrolling its first screen don't have to wait for all the media players.
            if (autoplay)
                el.Loaded(Here([weak, clip, st](auto&&, auto&&)
                    {
                        if (auto e = weak.get()) StartClip(e, clip, st);
                    }));
            // Stop decoding a feature whose illustration was scrolled out of view.
            // Observe the illustration itself, in its local (pre-Viewbox) coordinates.
            if (autoplay)
                el.EffectiveViewportChanged(Here([weak, clip, st](auto&&, mux::EffectiveViewportChangedEventArgs const& args)
                    {
                        auto e = weak.get();
                        if (!e || !e.IsLoaded()) return;
                        auto v = args.EffectiveViewport();
                        bool inView = v.Width > 0 && v.Height > 0 && v.X < e.ActualWidth() && v.Y < e.ActualHeight() &&
                                      v.X + v.Width > 0 && v.Y + v.Height > 0;
                        if (!inView && st->want) st->Stop();
                        else if (inView && !st->want) StartClip(e, clip, st);
                    }));
            // The page went (another one was picked, or the window closed): the player goes too.
            el.Unloaded([st](auto&&, auto&&) { st->Release(); });
            if (autoplay) return;
            // The tile's button marks pointer events handled, so these listen to handled ones too.
            auto play = [weak, clip, st](winrt::Windows::Foundation::IInspectable const&, mux::Input::PointerRoutedEventArgs const&)
                {
                    if (auto e = weak.get()) StartClip(e, clip, st);
                };
            hover.AddHandler(mux::UIElement::PointerEnteredEvent(), winrt::box_value(mux::Input::PointerEventHandler(play)), true);
            auto leave = [stop](winrt::Windows::Foundation::IInspectable const&, mux::Input::PointerRoutedEventArgs const&) { stop(); };
            for (auto ev : { mux::UIElement::PointerExitedEvent(), mux::UIElement::PointerCanceledEvent(), mux::UIElement::PointerCaptureLostEvent() })
                hover.AddHandler(ev, winrt::box_value(mux::Input::PointerEventHandler(leave)), true);
            // Reached with Tab or the arrows: it plays as under the pointer.
            if (focus)
            {
                focus.GotFocus(Here([weak, clip, st](auto&& sender, auto&&)
                    {
                        if (sender.template as<muxc::Control>().FocusState() != mux::FocusState::Keyboard) return;
                        if (auto e = weak.get()) StartClip(e, clip, st);
                    }));
                focus.LostFocus(Here([stop](auto&&, auto&&) { stop(); }));
            }
        }

        // Home's map: the wallpaper under it (read here, off the markup, at about the size it
        // shows at; once, while it is the same picture), a box opens its group on the Boxes page.
        void MapWallpaper(muxc::Border const& wall)
        {
            {
                std::wstring tag = winrt::unbox_value_or<winrt::hstring>(wall.Tag(), L"").c_str();
                size_t bar = tag.rfind(L'|');
                std::wstring path = bar == std::wstring::npos ? tag : tag.substr(0, bar);
                int pos = bar == std::wstring::npos ? 4 : _wtoi(tag.c_str() + bar + 1);
                WIN32_FILE_ATTRIBUTE_DATA fad{};
                bool exists = !path.empty() && GetFileAttributesExW(path.c_str(), GetFileExInfoStandard, &fad);
                std::wstring wallKey = tag;
                if (exists)
                {
                    wchar_t stamp[64];
                    swprintf_s(stamp, L"|%08lx%08lx|%08lx%08lx", fad.ftLastWriteTime.dwHighDateTime, fad.ftLastWriteTime.dwLowDateTime, fad.nFileSizeHigh, fad.nFileSizeLow);
                    wallKey += stamp;
                }
                if (g.mapBrush && wallKey == g.mapWall) return wall.Background(g.mapBrush);
                g.mapBrush = nullptr;
                g.mapWall = wallKey;
                if (!exists)
                    Log(L"settings: no wallpaper for the map ('%s')", path.c_str());
                if (exists)
                    try
                    {
                        mux::Media::Imaging::BitmapImage bmp;
                        bmp.DecodePixelWidth(720);
                        // Over the wallpaper's color, fading in once decoded (not popping in).
                        mux::ScalarTransition fade;
                        fade.Duration(std::chrono::milliseconds(220));
                        wall.Opacity(0.0);
                        wall.OpacityTransition(fade);
                        bmp.ImageOpened(Here([w = winrt::make_weak(wall)](auto&&, auto&&)
                            {
                                if (auto e = w.get()) e.Opacity(1.0);
                            }));
                        bmp.ImageFailed([path](auto&&, mux::ExceptionRoutedEventArgs const& e)
                            {
                                Log(L"settings: wallpaper for the map: %s: %s", path.c_str(), e.ErrorMessage().c_str());
                            });
                        bmp.UriSource(winrt::Windows::Foundation::Uri(FileUri(path)));
                        mux::Media::ImageBrush brush;
                        brush.ImageSource(bmp);
                        // Stretch, fit, else as fill (centered and tiled pictures: near enough).
                        brush.Stretch(pos == 2 ? mux::Media::Stretch::Fill : pos == 3 ? mux::Media::Stretch::Uniform : mux::Media::Stretch::UniformToFill);
                        wall.Background(brush);
                        g.mapBrush = brush;
                    }
                    catch (winrt::hresult_error const& e) { Log(L"settings: wallpaper for the map: %s", e.message().c_str()); }
            }
        }

        void WireMap(mux::FrameworkElement const& root)
        {
            if (auto wall = Find<muxc::Border>(root, L"MapWall")) MapWallpaper(wall);
            for (auto const& v : g.data.GetNamedArray(L"boxes", JsonArray()))
            {
                long long id = (long long)v.GetObject().GetNamedNumber(L"id", 0);
                if (auto b = Find<muxc::Button>(root, L"MapBox_" + std::to_wstring(id)))
                    b.Click(Here([id](auto&&, auto&&) { OpenFace(L"boxsettings", id); }));
            }
        }

        // The map in its place on Home's page (`page`), made again only when it changed: a box
        // moved on the desktop redraws the map, not the page.
        void PutMap(mux::FrameworkElement const& page)
        {
            auto host = page ? Find<muxc::Border>(page, L"HomeMap") : muxc::Border{ nullptr };
            if (!host) return;
            if (host.Child() && g_mapNext == g.mapXaml) return;
            double t0 = NowMs();
            std::wstring x = g_mapNext;
            if (x.rfind(L"<Border ", 0) != 0) return;
            x.insert(7, L" xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" xmlns:x=\"http://schemas.microsoft.com/winfx/2006/xaml\"");
            mux::FrameworkElement map{ nullptr };
            if (!Guarded(L"the map", [&] { map = LoadXaml(x); })) return;
            bool again = host.Child() != nullptr;
            host.Child(map);
            WireMap(map);
            g.mapXaml = g_mapNext;
            if (Timing() || again) Log(L"settings: Home's map made%s in %.1f ms", again ? L" again" : L"", NowMs() - t0);
        }

        // Home's map and counts: a count opens its page.
        void WireHome(mux::FrameworkElement const& root)
        {
            PutMap(root);
            for (const wchar_t* tag : { L"boxes", L"icons", L"pages", L"rules" })
                if (auto b = Find<muxc::Button>(root, L"Stat_" + std::wstring(tag)))
                    b.Click(Here([t = std::wstring(tag)](auto&&, auto&&) { GoTo(t); }));
        }

        // Home's feature tiles and shortcuts are laid out once the first frame is drawn: they are
        // below the fold at the window's usual size (and come a frame later where they are not),
        // so the window shows sooner. Only for a page shown from the top.
        void DeferLater(mux::FrameworkElement const& root)
        {
            if (g.page != L"home" || !root) return;
            auto later = std::make_shared<std::vector<winrt::weak_ref<mux::UIElement>>>();
            for (auto const& t : kTiles)
                if (auto e = Find<mux::UIElement>(root, L"TileG_" + std::wstring(t.page)))
                    {
                        e.Visibility(mux::Visibility::Collapsed);
                        later->push_back(e);
                    }
            if (auto e = Find<mux::UIElement>(root, L"HomeMore"))
            {
                e.Visibility(mux::Visibility::Collapsed);
                later->push_back(e);
            }
            if (later->empty()) return;
            root.Loaded(Here([later](auto&&, auto&&)
                {
                    auto token = std::make_shared<winrt::event_token>();
                    *token = mux::Media::CompositionTarget::Rendered([later, token](auto&&, auto&&)
                        {
                            mux::Media::CompositionTarget::Rendered(*token);
                            for (auto& w : *later)
                                if (auto e = w.get()) e.Visibility(mux::Visibility::Visible);
                        });
                }));
        }

        // A place search: the words are sent once typing pauses; the core answers with the places
        // it found (ShowPlaces), and the one picked goes back by its number in that list.
        void WirePlace(mux::FrameworkElement const& root, const std::wstring& p, double id)
        {
            auto box = Find<muxc::AutoSuggestBox>(root, p + L"Place");
            if (!box) return;
            box.TextChanged(Here([id](muxc::AutoSuggestBox const& s, muxc::AutoSuggestBoxTextChangedEventArgs const& e)
            {
                if (e.Reason() != muxc::AutoSuggestionBoxTextChangeReason::UserInput) return;
                std::wstring q = s.Text().c_str();
                q.erase(0, q.find_first_not_of(L' '));
                q.erase(q.find_last_not_of(L' ') + 1);
                g.placeFor = id;
                g.placeText = q;
                g.placeList.clear();
                if (g.placeTimer) g.placeTimer.Stop();
                if (q.size() < 2) { s.ItemsSource(nullptr); return; }
                if (!g.placeTimer)
                {
                    g.placeTimer = g.window.DispatcherQueue().CreateTimer();
                    g.placeTimer.Interval(std::chrono::milliseconds(250));
                    g.placeTimer.IsRepeating(false);
                    g.placeTimer.Tick(Here([](auto&&, auto&&) { if (g.window) Send(L"widget", g.placeFor, L"placeQuery", JsonValue::CreateStringValue(g.placeText)); }));
                }
                g.placeTimer.Start();
            }));
            box.QuerySubmitted(Here([id](muxc::AutoSuggestBox const& s, muxc::AutoSuggestBoxQuerySubmittedEventArgs const& e)
            {
                if (g.placeFor != id || g.placeList.empty()) return;
                int pick = 0;
                if (auto c = e.ChosenSuggestion())
                {
                    std::wstring t = winrt::unbox_value_or<winrt::hstring>(c, L"").c_str();
                    pick = -1;
                    for (size_t i = 0; i < g.placeList.size(); i++)
                        if (g.placeList[i] == t) { pick = (int)i; break; }
                }
                if (pick < 0) return;
                Send(L"widget", id, L"place", JsonValue::CreateNumberValue(pick));
                g.placeList.clear();
                s.ItemsSource(nullptr);
                s.Text(L"");
            }));
        }

        // "2026-11-27" as the date picker's value (at noon there, clear of a clock change).
        winrt::Windows::Foundation::IReference<winrt::Windows::Foundation::DateTime> PickerDate(const std::wstring& iso)
        {
            SYSTEMTIME st{};
            if (swscanf_s(iso.c_str(), L"%hu-%hu-%hu", &st.wYear, &st.wMonth, &st.wDay) != 3) return nullptr;
            st.wHour = 12;
            FILETIME local{}, utc{};
            if (!SystemTimeToFileTime(&st, &local) || !LocalFileTimeToFileTime(&local, &utc)) return nullptr;
            auto dt = winrt::clock::from_file_time(winrt::file_time{ ((uint64_t)utc.dwHighDateTime << 32) | utc.dwLowDateTime });
            return winrt::box_value(dt).as<winrt::Windows::Foundation::IReference<winrt::Windows::Foundation::DateTime>>();
        }

        void WireGroup(mux::FrameworkElement const& root, const std::wstring& name, std::set<long long>* open, long long key);

        // One widget's content, appearance and behavior.
        void WireWidgetCards(mux::FrameworkElement const& root, double id)
        {
            std::wstring p = L"W" + std::to_wstring((long long)id);
            using P = std::pair<const wchar_t*, const wchar_t*>;
            for (auto [name, key] : { P{ L"Size", L"size" }, P{ L"Face", L"opt.face" }, P{ L"H24", L"opt.h24" }, P{ L"Weight", L"opt.weight" }, P{ L"Align", L"opt.align" },
                                      P{ L"Marks", L"opt.marks" }, P{ L"Units", L"opt.units" }, P{ L"Detail", L"opt.detail" }, P{ L"Every", L"opt.every" }, P{ L"Frame", L"opt.frame" },
                                      P{ L"Fit", L"opt.fit" }, P{ L"Transition", L"opt.transition" }, P{ L"Font", L"opt.font" }, P{ L"TextStyle", L"opt.textstyle" },
                                      P{ L"NoteStyle", L"opt.notestyle" }, P{ L"Paper", L"opt.paper" }, P{ L"ArtBackdrop", L"opt.artbackdrop" },
                                      P{ L"ArtFit", L"opt.artfit" }, P{ L"Controls", L"opt.controls" }, P{ L"ButtonStyle", L"opt.buttonstyle" }, P{ L"Material", L"material" }, P{ L"Theme", L"theme" }, P{ L"Tone", L"opt.tone" },
                                      P{ L"BtView", L"opt.view" }, P{ L"BtDevice", L"opt.device" }, P{ L"GpuCard", L"opt.gpucard" } })
                OnCombo(root, p + name, [id, key = key](std::wstring v) { Send(L"widget", id, key, JsonValue::CreateStringValue(v)); });
            OnCombo(root, p + L"WxStyle", [id](std::wstring v) { Send(L"widget", id, L"wxstyle", JsonValue::CreateStringValue(v)); });
            for (const wchar_t* k : kWeathers)
                OnCombo(root, p + k, [id, key = std::wstring(L"opt.") + k](std::wstring v) { Send(L"widget", id, key.c_str(), JsonValue::CreateStringValue(v)); });
            for (auto [name, key] : { P{ L"Text", L"opt.text" }, P{ L"Accent", L"opt.accent" }, P{ L"IconColor", L"opt.iconcolor" }, P{ L"CpuColor", L"opt.cpucolor" }, P{ L"GpuColor", L"opt.gpucolor" }, P{ L"MemColor", L"opt.memcolor" }, P{ L"DiskColor", L"opt.diskcolor" }, P{ L"NetColor", L"opt.netcolor" } })
                WireColor(root, p + name, ItemOwner(true, id, L"opts"), key + 4, [id, key = key](std::wstring v) { Send(L"widget", id, key, JsonValue::CreateStringValue(v)); });
            // (Automatic until set: a reset makes them so again.)
            for (auto [name, key] : { P{ L"Radius", L"opt.radius" }, P{ L"ArtRadius", L"opt.artradius" }, P{ L"FSize", L"opt.fsize" },
                                      P{ L"ArtBlur", L"opt.artblur" }, P{ L"ArtStrength", L"opt.artstrength" }, P{ L"ButtonScale", L"opt.buttonscale" },
                                      P{ L"WeeksBack", L"opt.weeksback" }, P{ L"Squares", L"opt.squares" }, P{ L"SquareGap", L"opt.squaregap" } })
                OnSlider(root, p + name, [id, key = key](double v) { Send(L"widget", id, key, JsonValue::CreateNumberValue(v)); },
                         [id, key = key] { Send(L"widget", id, key, JsonValue::CreateStringValue(L"")); });
            for (auto [name, key] : { P{ L"Seconds", L"opt.seconds" }, P{ L"Date", L"opt.date" }, P{ L"Numbers", L"opt.numbers" }, P{ L"Weeks", L"opt.weeks" }, P{ L"Red", L"opt.red" },
                                      P{ L"Sky", L"opt.sky" }, P{ L"Shuffle", L"opt.shuffle" }, P{ L"Sub", L"opt.sub" }, P{ L"Caption", L"opt.caption" }, P{ L"Lock", L"locked" }, P{ L"Stay", L"opt.stayVisible" }, P{ L"Bg", L"background" },
                                      P{ L"Shadow", L"opt.shadow" }, P{ L"Anim", L"opt.anim" }, P{ L"Effects", L"opt.effects" }, P{ L"HideDone", L"opt.hidedone" },
                                      P{ L"Cpu", L"opt.cpu" }, P{ L"Gpu", L"opt.gpu" }, P{ L"Mem", L"opt.mem" }, P{ L"Disk", L"opt.disk" }, P{ L"Net", L"opt.net" }, P{ L"Art", L"opt.art" }, P{ L"Progress", L"opt.progress" }, P{ L"Count", L"opt.count" }, P{ L"AppName", L"opt.appname" }, P{ L"Stamp", L"opt.stamp" },
                                      P{ L"Artist", L"opt.artist" }, P{ L"Lyrics", L"opt.lyrics" }, P{ L"LyricsWords", L"opt.lyricswords" }, P{ L"Timestamps", L"opt.timestamps" }, P{ L"ArtAccent", L"opt.artaccent" } })
                OnToggle(root, p + name, L"widget", key, id);
            OnToggle(root, p + L"AiClaude", L"widget", L"opt.aiClaude", id);
            OnCombo(root, p + L"Quick", [](std::wstring v) { Send(L"widget", 0, L"quickPaste", JsonValue::CreateStringValue(v)); });
            OnCombo(root, p + L"ClipKeep", [](std::wstring v) { Send(L"widget", 0, L"clipKeep", JsonValue::CreateStringValue(v)); });
            OnToggle(root, p + L"AiCodex", L"widget", L"opt.aiCodex", id);
            OnToggle(root, p + L"AiAntigravity", L"widget", L"opt.aiAntigravity", id);
            OnConfirm(root, p + L"ClearClipboard", L"askClearClip", L"askClearClipBody", L"okClear", nullptr, [id] { Send(L"widget", id, L"clearClipboard", JsonValue::CreateBooleanValue(true), false); });
            OnClick(root, p + L"GithubRemove", L"widget", id, L"clearGithubToken");
            WireSecret(root, p + L"GithubPassword", p + L"GithubSave", [id](winrt::hstring const& token) { Send(L"widgetSecret", id, L"githubToken", JsonValue::CreateStringValue(token), false); });
            OnToggle(root, p + L"Side", L"widget", L"toSidebar", id);
            OnText(root, p + L"TodoTitle", L"widget", id, L"opt.title");
            OnText(root, p + L"Symbols", L"widget", id, L"symbols");
            OnText(root, p + L"NoteTitle", L"widget", id, L"opt.title");
            OnConfirm(root, p + L"ClearDone", L"askClearDone", nullptr, L"okClear", L"undoneDone", [id] { Send(L"widget", id, L"clearDone", JsonValue::CreateBooleanValue(true), false); });
            OnClick(root, p + L"Pick", L"widget", id, L"folder");
            OnClick(root, p + L"Remove", L"widget", id, L"remove");
            OnClick(root, p + L"PlaceClear", L"widget", id, L"clearPlace");
            WireStyle(root, p, L"widget", id);
            WirePlace(root, p, id);
        }

        // Widgets: each widget's options, and the calendar's holidays and events.
        void WireWidgets(mux::FrameworkElement const& root)
        {
            auto wd = g.data.GetNamedObject(L"widgets", JsonObject());
            for (auto const& v : wd.GetNamedArray(L"list", JsonArray()))
            {
                double id = v.GetObject().GetNamedNumber(L"id");
                if (auto b = Find<muxc::Button>(root, L"W" + std::to_wstring((long long)id) + L"Edit"))
                    b.Click(Here([id](auto&&, auto&&) { OpenFace(L"widgetsettings", (long long)id); }));
            }
            OnCombo(root, L"CalHolidays", [](std::wstring v) { Send(L"calendar", 0, L"holidays", JsonValue::CreateStringValue(v)); });
            // Data sources.
            OnCombo(root, L"SrcWeather", [](std::wstring v) { Send(L"sources", 0, L"weather", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"SrcStocks", [](std::wstring v) { Send(L"sources", 0, L"stocks", JsonValue::CreateStringValue(v)); });
            OnText(root, L"SrcWeatherUrl", L"sources", 0, L"weatherUrl");
            WireSecret(root, L"SrcKey", L"SrcKeySave", [](winrt::hstring const& key) { Send(L"sources", 0, L"key", JsonValue::CreateStringValue(key), false); });
            if (auto b = Find<muxc::Button>(root, L"SrcKeyRemove"))
                b.Click(Here([](auto&&, auto&&) { Send(L"sources", 0, L"key", JsonValue::CreateStringValue(L""), false); }));
            OnToggle(root, L"WidgetMatchBoxes", L"widget", L"matchBoxes");
            WireColor(root, L"WidgetIconColor", [] { return g.data.GetNamedObject(L"widgets", JsonObject()); }, L"iconColor", [](std::wstring v) { Send(L"widget", 0, L"iconColor", JsonValue::CreateStringValue(v)); });
            OnToggle(root, L"WidgetAccentGlass", L"widget", L"accentGlass");
            OnCombo(root, L"WidgetTheme", [](std::wstring v) { if (!g.wiring) SendStyle(L"widgets", v.c_str()); });
            OnCombo(root, L"WidgetMaterial", [](std::wstring v) { Send(L"widget", 0, L"defaultMaterial", JsonValue::CreateStringValue(v)); });
            OnSlider(root, L"WidgetClear", [](double v) { Send(L"widget", 0, L"defaultClear", JsonValue::CreateNumberValue(v / 100.0)); });
            OnSlider(root, L"WidgetClearFrost", [](double v) { Send(L"widget", 0, L"defaultClear", JsonValue::CreateNumberValue(1.0 - v / 100.0)); });
            // The sidebar.
            OnToggle(root, L"SideOn", L"widget", L"sidebar.on");
            OnToggle(root, L"SidePinned", L"widget", L"sidebar.pinned");
            OnCombo(root, L"SideOpen", [](std::wstring v) { Send(L"widget", 0, L"sidebar.open", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"SideEdge", [](std::wstring v) { Send(L"widget", 0, L"sidebar.edge", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"SideScreen", [](std::wstring v) { Send(L"widget", 0, L"sidebar.screen", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"SideBg", [](std::wstring v) { Send(L"widget", 0, L"sidebar.look.bg", JsonValue::CreateStringValue(v)); });
            WireColor(root, L"SideColor", [] { return g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedObject(L"sidebar", JsonObject()).GetNamedObject(L"look", JsonObject()); }, L"color",
                      [](std::wstring v) { Send(L"widget", 0, L"sidebar.look.color", JsonValue::CreateStringValue(v)); });
            OnSlider(root, L"SideOpacity", [](double v) { Send(L"widget", 0, L"sidebar.look.opacity", JsonValue::CreateNumberValue(1.0 - v / 100.0)); });
            OnSlider(root, L"SideBlur", [](double v) { Send(L"widget", 0, L"sidebar.look.blur", JsonValue::CreateNumberValue(v)); });
            OnSlider(root, L"SideRadius", [](double v) { Send(L"widget", 0, L"sidebar.look.radius", JsonValue::CreateNumberValue(v)); });
            OnToggle(root, L"SideShadow", L"widget", L"sidebar.look.shadow");
            OnCombo(root, L"SideScheme", [](std::wstring v) { Send(L"widget", 0, L"sidebar.look.scheme", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"SideSchemeAccent", [](std::wstring v) { Send(L"widget", 0, L"sidebar.look.schemeAccent", JsonValue::CreateStringValue(v)); });
            OnToggle(root, L"SideSchemeWidgets", L"widget", L"sidebar.look.schemeWidgets");
            OnSlider(root, L"SideMargin", [](double v) { Send(L"widget", 0, L"sidebar.look.margin", JsonValue::CreateNumberValue(v)); });
            OnSlider(root, L"SideGap", [](double v) { Send(L"widget", 0, L"sidebar.look.gap", JsonValue::CreateNumberValue(v)); });
            OnCombo(root, L"SideOutline", [](std::wstring v) { Send(L"widget", 0, L"sidebar.look.outline", JsonValue::CreateStringValue(v)); });
            WireColor(root, L"SideOutlineColor", [] { return g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedObject(L"sidebar", JsonObject()).GetNamedObject(L"look", JsonObject()); }, L"outlineColor",
                      [](std::wstring v) { Send(L"widget", 0, L"sidebar.look.outlineColor", JsonValue::CreateStringValue(v)); },
                      [] { return std::wstring(g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedObject(L"sidebar", JsonObject()).GetNamedObject(L"look", JsonObject()).GetNamedString(L"outlineRgb", L"").c_str()); });
            OnSlider(root, L"SideOutlineW", [](double v) { Send(L"widget", 0, L"sidebar.look.outlineW", JsonValue::CreateNumberValue(v)); });
            auto events = wd.GetNamedObject(L"calendar", JsonObject()).GetNamedArray(L"events", JsonArray());
            for (uint32_t i = 0; i < events.Size(); i++)
                OnConfirm(root, L"CalDel" + std::to_wstring(i), L"askRemoveEvent", nullptr, L"okDelete", L"undoneEvent", [i] { Send(L"calendar", 0, L"removeEvent", JsonValue::CreateNumberValue(i), false); });
            auto title = Find<muxc::TextBox>(root, L"CalTitle");
            auto date = Find<muxc::CalendarDatePicker>(root, L"CalDate");
            auto time = Find<muxc::TimePicker>(root, L"CalTime");
            auto repeat = Find<muxc::ComboBox>(root, L"CalRepeat");
            auto addBtn = Find<muxc::Button>(root, L"CalAddBtn");
            if (!title || !date || !time || !repeat || !addBtn) return;
            // Opened from a day's "Add event" on the desktop: that day, and the title ready for typing.
            if (!g.eventDate.empty())
            {
                if (auto d = PickerDate(g.eventDate)) date.Date(d);
                g.eventDate.clear();
                title.Loaded(Here([](auto&& sender, auto&&) { sender.template as<muxc::TextBox>().Focus(mux::FocusState::Programmatic); }));
            }
            auto add = [t = winrt::make_weak(title), d = winrt::make_weak(date), tm = winrt::make_weak(time), y = winrt::make_weak(repeat)]
            {
                auto title = t.get();
                auto date = d.get();
                auto time = tm.get();
                auto repeat = y.get();
                if (!title || !date || !time || !repeat) return;
                std::wstring what = title.Text().c_str();
                what.erase(0, what.find_first_not_of(L' '));
                what.erase(what.find_last_not_of(L' ') + 1);
                if (what.empty()) { title.Focus(mux::FocusState::Programmatic); return; }
                // The day picked (today when none was), in this PC's time zone.
                SYSTEMTIME st{};
                if (auto v = date.Date())
                {
                    uint64_t ft = winrt::clock::to_file_time(v.Value()).value;
                    FILETIME utc{ (DWORD)ft, (DWORD)(ft >> 32) }, local{};
                    FileTimeToLocalFileTime(&utc, &local);
                    FileTimeToSystemTime(&local, &st);
                }
                else
                    GetLocalTime(&st);
                wchar_t day[16];
                swprintf_s(day, L"%04u-%02u-%02u", st.wYear, st.wMonth, st.wDay);
                std::wstring hm;
                if (auto v = time.SelectedTime())
                {
                    long long m = std::chrono::duration_cast<std::chrono::minutes>(v.Value()).count();
                    wchar_t b[8];
                    swprintf_s(b, L"%02lld:%02lld", (m / 60) % 24, m % 60);
                    hm = b;
                }
                JsonObject e;
                e.SetNamedValue(L"title", JsonValue::CreateStringValue(what));
                e.SetNamedValue(L"date", JsonValue::CreateStringValue(day));
                e.SetNamedValue(L"time", JsonValue::CreateStringValue(hm));
                auto chosen = repeat.SelectedItem().try_as<muxc::ComboBoxItem>();
                e.SetNamedValue(L"repeat", JsonValue::CreateStringValue(chosen ? winrt::unbox_value_or<winrt::hstring>(chosen.Tag(), L"") : L""));
                Send(L"calendar", 0, L"addEvent", e);
            };
            addBtn.Click(Here([add](auto&&, auto&&) { add(); }));
            title.KeyDown(Here([add](auto&&, mux::Input::KeyRoutedEventArgs const& e)
            {
                if (e.Key() != winrt::Windows::System::VirtualKey::Enter) return;
                e.Handled(true);
                add();
            }));
        }

        // ------------------------------------------------------------ narrow windows
        // What a page's markup tags is laid out for the page's width (DIPs):
        //   "CardW"     a card with a wide control: the control goes under the text
        //   "CardB"     a card with a button: the same, on a narrower page
        //   "Flow[|w]"  a row of things: one under the other below `w` (600)
        //   "Tiles|n|w" pictures: n to a row, or as few as fit at `w` each
        constexpr double kCardWrap = 560, kButtonWrap = 476, kFlowWrap = 600, kReflowFrom = 780;

        void Reflow(mux::UIElement const& e, double w)
        {
            if (auto ex = e.try_as<muxc::Expander>())
            {
                if (auto c = ex.Content().try_as<mux::UIElement>()) Reflow(c, w - 2);
                return;
            }
            if (auto b = e.try_as<muxc::Border>())
            {
                if (auto c = b.Child()) Reflow(c, w);
                return;
            }
            auto panel = e.try_as<muxc::Panel>();
            if (!panel) return;
            auto kids = panel.Children();
            if (auto grid = e.try_as<muxc::Grid>())
            {
                std::wstring tag = winrt::unbox_value_or<winrt::hstring>(grid.Tag(), L"").c_str();
                auto num = [&](size_t bar) { return bar == std::wstring::npos ? 0.0 : _wtof(tag.c_str() + bar + 1); };
                if ((tag == L"CardW" || tag == L"CardB") && kids.Size())
                {
                    bool under = w < (tag == L"CardW" ? kCardWrap : kButtonWrap);
                    auto c = kids.GetAt(kids.Size() - 1).as<mux::FrameworkElement>();
                    muxc::Grid::SetRow(c, under ? 1 : 0);
                    muxc::Grid::SetColumn(c, under ? 0 : 2);
                    muxc::Grid::SetColumnSpan(c, under ? 3 : 1);
                    c.Margin(mux::ThicknessHelper::FromLengths(0, under ? 8 : 0, 0, 0));
                    // Fixed widths, no wider than the card.
                    std::function<void(mux::UIElement const&)> fit = [&](mux::UIElement const& u)
                    {
                        auto fe = u.try_as<mux::FrameworkElement>();
                        if (fe && !std::isnan(fe.Width()) && (u.try_as<muxc::ComboBox>() || u.try_as<muxc::TextBox>() || u.try_as<muxc::AutoSuggestBox>()))
                            fe.Width(std::clamp(w - 34 - 40, 120.0, (double)kCtlW));
                        else if (auto p = u.try_as<muxc::Grid>(); p && !std::isnan(p.Width()))
                            p.Width(std::clamp(w - 34, 180.0, (double)kCtlW + 40));
                        else if (auto p2 = u.try_as<muxc::Panel>())
                            for (auto const& k : p2.Children()) fit(k);
                    };
                    fit(c);
                }
                else if (tag.rfind(L"Flow", 0) == 0)
                {
                    size_t bar = tag.find(L'|');
                    bool stack = w < (bar == std::wstring::npos ? kFlowWrap : num(bar));
                    int n = (int)kids.Size();
                    for (int i = 0; i < n; i++)
                    {
                        auto c = kids.GetAt(i).as<mux::FrameworkElement>();
                        muxc::Grid::SetRow(c, stack ? i : 0);
                        muxc::Grid::SetColumn(c, stack ? 0 : i);
                        muxc::Grid::SetColumnSpan(c, stack ? n : 1);
                    }
                    grid.RowSpacing(stack ? 8 : 0);
                }
                else if (tag.rfind(L"Tiles|", 0) == 0)
                {
                    size_t bar = tag.find(L'|', 6);
                    int most = _wtoi(tag.c_str() + 6);
                    int n = std::clamp((int)((w + 8) / (num(bar) + 8)), 1, (std::max)(most, 1));
                    // Balance a single leftover tile without increasing the row count.
                    int count = (int)kids.Size();
                    if (count > n && count % n == 1)
                    {
                        int rows = (count + n - 1) / n;
                        n = (count + rows - 1) / rows;
                    }
                    auto cols = grid.ColumnDefinitions();
                    if ((int)cols.Size() != n)
                    {
                        while ((int)cols.Size() > n) cols.RemoveAtEnd();
                        while ((int)cols.Size() < n)
                        {
                            muxc::ColumnDefinition d;
                            d.Width(mux::GridLengthHelper::FromValueAndType(1, mux::GridUnitType::Star));
                            cols.Append(d);
                        }
                        auto rows = grid.RowDefinitions();
                        int need = ((int)kids.Size() + n - 1) / n;
                        while ((int)rows.Size() > need) rows.RemoveAtEnd();
                        while ((int)rows.Size() < need)
                        {
                            muxc::RowDefinition d;
                            d.Height(mux::GridLengthHelper::Auto());
                            rows.Append(d);
                        }
                        for (int i = 0; i < (int)kids.Size(); i++)
                        {
                            auto c = kids.GetAt(i).as<mux::FrameworkElement>();
                            muxc::Grid::SetRow(c, i / n);
                            muxc::Grid::SetColumn(c, i % n);
                        }
                    }
                    return;
                }
            }
            for (auto const& k : kids) Reflow(k, w);
        }

        void WireReflow(mux::FrameworkElement const& root)
        {
            auto body = Find<muxc::StackPanel>(root, L"PageBody");
            if (!body) return;
            body.SizeChanged(Here([done = std::make_shared<int>(0)](auto&& sender, mux::SizeChangedEventArgs const& e)
            {
                double w = e.NewSize().Width;
                // (0: a wide page, as its markup is. Every 4 DIPs otherwise: fixed widths follow.)
                int at = w >= kReflowFrom ? 0 : 1 + (int)(w / 4);
                if (at == *done) return;
                *done = at;
                for (auto const& k : sender.template as<muxc::StackPanel>().Children()) Reflow(k, w);
            }));
        }

        void RememberGroups(mux::FrameworkElement const& root, std::initializer_list<const wchar_t*> names);

        void WireBoxLook(mux::FrameworkElement const& root, double id)
        {
            // (Moving a slider sends no new data back, so Reset is turned on here.)
            auto back = winrt::make_weak(Find<muxc::Button>(root, L"BsLookReset"));
            auto send = [id, back](const wchar_t* key, IJsonValue const& v)
            {
                if (auto b = back.get()) b.IsEnabled(true);
                Send(L"box", id, (std::wstring(L"look.") + key).c_str(), v);
            };
            auto num = [&](const wchar_t* name, const wchar_t* key, double per) { OnSlider(root, name, [=](double v) { send(key, JsonValue::CreateNumberValue(v / per)); }); };
            num(L"BsRadius", L"radius", 1);
            num(L"BsOutlineW", L"outlineW", 1);
            num(L"BsBand", L"band", 100);
            num(L"BsTitleSize", L"titleSize", 1);
            for (auto const& [name, key] : std::initializer_list<std::pair<const wchar_t*, const wchar_t*>>{ { L"BsOutline", L"outline" }, { L"BsTabStyle", L"tabStyle" }, { L"BsBar", L"titleBar" }, { L"BsAlign", L"align" }, { L"BsTitleFont", L"titleFont" }, { L"BsTitleWeight", L"titleWeight" } })
                OnCombo(root, name, [=](std::wstring v) { if (!g.wiring) send(key, JsonValue::CreateStringValue(v)); });
            for (auto const& [name, key] : std::initializer_list<std::pair<const wchar_t*, const wchar_t*>>{ { L"BsCompact", L"look.compact" }, { L"BsTabFill", L"look.tabFill" }, { L"BsTitleButtons", L"look.titleButtons" }, { L"BsButtonsAlways", L"look.buttonsAlways" }, { L"BsTitlesHover", L"look.titlesHover" }, { L"BsScrollHover", L"look.scrollHover" } })
                OnToggle(root, name, L"box", key, id);
            if (auto b = Find<muxc::Button>(root, L"BsLookReset")) b.Click(Here([id](auto&&, auto&&) { Send(L"box", id, L"look.reset", JsonValue::CreateBooleanValue(true), false); }));
            RememberGroups(root, { L"BsLookSurface", L"BsLookTitles", L"BsLookControls" });
        }

        // One box's options (in its group on the Boxes page).
        void WireBoxCards(mux::FrameworkElement const& root, double id)
        {
            std::wstring p = L"Box" + std::to_wstring((long long)id);
            WireStyle(root, p, L"box", id);
            OnCombo(root, p + L"Material", [id](std::wstring v) { Send(L"box", id, L"material", JsonValue::CreateStringValue(v)); });
            OnText(root, p + L"Title", L"box", id, L"title");
            OnClick(root, p + L"Remove", L"box", id, L"remove");
        }

        // A command a menu entry gave before (the core runs it as that entry did), for a box.
        void SendCmd(const std::wstring& cmd, double box)
        {
            Send(L"cmd", box, cmd.c_str(), JsonValue::CreateNullValue(), false);
        }

        // A switch that calls `f` with its new state (and says On / Off beside it, as OnToggle's).
        void OnSwitch(mux::FrameworkElement const& root, const std::wstring& name, std::function<void(bool)> f)
        {
            if (auto t = Find<muxc::ToggleSwitch>(root, name))
                t.Toggled(Here([f](auto&& sender, auto&&)
                    {
                        auto t = sender.template as<muxc::ToggleSwitch>();
                        if (auto row = t.Parent().template try_as<muxc::StackPanel>(); row && row.Children().Size() > 0)
                            if (auto state = row.Children().GetAt(0).template try_as<muxc::TextBlock>())
                                state.Text(winrt::hstring(Str(t.IsOn() ? L"toggleOn" : L"toggleOff")));
                        if (!g.wiring) f(t.IsOn());
                    }));
        }

        // ------------------------------------------------------------ the faces: wiring
        // The window sized for the face it shows: Settings as it opens; Box settings narrow,
        // beside the pointer (where the box was right-clicked); the gallery and setup centered.
        PerWindow<std::wstring> g_sizedFor_{ L"-" };  // the face the window was last sized for ("": Settings)
#define g_sizedFor g_sizedFor_()

        // A face's size the user left it at (in DIPs), kept between windows and runs.
        std::wstring FaceSizeFile()
        {
            wchar_t buf[MAX_PATH];
            if (DWORD n = GetEnvironmentVariableW(L"DBX_PROFILE", buf, MAX_PATH); n && n < MAX_PATH) return std::wstring(buf) + L"\\windows.ini";
            if (!GetEnvironmentVariableW(L"LOCALAPPDATA", buf, MAX_PATH)) return L"";
            return std::wstring(buf) + L"\\Deskboxes\\windows.ini";
        }
        void SaveFaceSize()
        {
            if (!IsFace(g.page) || !g.hwnd || IsZoomed(g.hwnd) || IsIconic(g.hwnd)) return;
            RECT r{};
            if (!GetWindowRect(g.hwnd, &r)) return;
            UINT dpi = GetDpiForWindow(g.hwnd);
            std::wstring v = std::to_wstring(MulDiv(r.right - r.left, 96, dpi)) + L"," + std::to_wstring(MulDiv(r.bottom - r.top, 96, dpi));
            auto f = FaceSizeFile();
            if (!f.empty()) WritePrivateProfileStringW(L"size", g.page.c_str(), v.c_str(), f.c_str());
        }
        bool SavedFaceSize(const std::wstring& face, int& w, int& h)
        {
            auto f = FaceSizeFile();
            wchar_t buf[64]{};
            if (f.empty() || !GetPrivateProfileStringW(L"size", face.c_str(), L"", buf, 64, f.c_str())) return false;
            int sw = 0, sh = 0;
            if (swscanf_s(buf, L"%d,%d", &sw, &sh) != 2 || sw < 300 || sh < 300) return false;
            w = sw; h = sh;
            return true;
        }

        void FitFace(bool force)
        {
            if (!g.window || !g.hwnd) return;
            std::wstring want = IsFace(g.page) ? g.page : L"";
            if (!force && want == g_sizedFor) return;
            bool first = g_sizedFor == L"-";
            g_sizedFor = want;
            // (Settings opened as Settings: MakeWindow sized it already.)
            if (first && want.empty()) return;
            POINT pt{}; GetCursorPos(&pt);
            HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
            MONITORINFO mi{ sizeof(mi) }; GetMonitorInfoW(mon, &mi);
            UINT dpi = 96, dpiY = 96;
            using GetDpiForMonitorFn = HRESULT(WINAPI*)(HMONITOR, int, UINT*, UINT*);
            if (auto shcore = LoadLibraryExW(L"shcore.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32))
            {
                if (auto f = reinterpret_cast<GetDpiForMonitorFn>(GetProcAddress(shcore, "GetDpiForMonitor"))) f(mon, 0, &dpi, &dpiY);
                FreeLibrary(shcore);
            }
            int w = 1040, h = 820;
            // (Box settings: wide enough for a card's text beside its control.)
            if (want == L"boxsettings" || want == L"widgetsettings") { w = 760; h = 820; }
            else if (want == L"gallery") { w = 920; h = 760; }
            else if (want == L"welcome") { w = 860; h = 740; }
            if (!want.empty()) SavedFaceSize(want, w, h);
            auto& wa = mi.rcWork;
            w = std::min<int>(MulDiv(w, dpi, 96), wa.right - wa.left);
            h = std::min<int>(MulDiv(h, dpi, 96), wa.bottom - wa.top);
            int x = wa.left + (wa.right - wa.left - w) / 2, y = wa.top + (wa.bottom - wa.top - h) / 2;
            if (want == L"boxsettings" || want == L"widgetsettings")
            {
                // Beside the pointer, on the side with room; within the work area.
                x = pt.x + MulDiv(24, dpi, 96) + w <= wa.right ? pt.x + MulDiv(24, dpi, 96) : pt.x - MulDiv(24, dpi, 96) - w;
                y = pt.y - MulDiv(60, dpi, 96);
                x = std::clamp<int>(x, wa.left, wa.right - w);
                y = std::clamp<int>(y, wa.top, wa.bottom - h);
            }
            if (IsZoomed(g.hwnd)) ShowWindow(g.hwnd, SW_RESTORE);
            // (Opened from the same place as another that is still there: not right on top of it.)
            const int by = MulDiv(32, dpi, 96);
            for (int tries = 0; tries < 12; tries++)
            {
                bool taken = false;
                for (auto const& s : g_states)
                    if (RECT r{}; s.get() != g_cur && s->hwnd && IsWindowVisible(s->hwnd) && GetWindowRect(s->hwnd, &r))
                        taken |= std::abs(r.left - x) < by && std::abs(r.top - y) < by;
                if (!taken) break;
                x += by;
                y += by;
                if (x + w > wa.right) x = wa.left;
                if (y + h > wa.bottom) y = wa.top;
            }
            g.window.AppWindow().MoveAndResize({ x, y, w, h });
        }

        void OpenFace(const std::wstring& tag, long long box, std::wstring find)
        {
            if (!g.window) return;
            // Each has a window of its own (opened, or brought to the front): this one is left as it is.
            State* to = IsFace(tag) ? FaceState(FaceKey(tag, tag == L"boxsettings" ? OpenTab(g.data, box) : box)) : SettingsState();
            if (to != g_cur)
            {
                JsonObject d;
                for (auto const& f : g.data) d.Insert(f.Key(), f.Value());
                d.SetNamedValue(L"page", JsonValue::CreateStringValue(tag == L"welcome" ? L"setup" : tag));
                if (d.HasKey(L"focusTab")) d.Remove(L"focusTab");
                if (box && tag == L"boxsettings") d.SetNamedValue(L"focusBox", JsonValue::CreateNumberValue((double)box));
                else if (d.HasKey(L"focusBox")) d.Remove(L"focusBox");
                // (Not a widget's group or a calendar day the other window was opened for.)
                JsonObject wd;
                for (auto const& f : g.data.GetNamedObject(L"widgets", JsonObject()))
                    if (f.Key() != L"focus" && f.Key() != L"eventDate" && f.Key() != L"focusSources") wd.Insert(f.Key(), f.Value());
                if (tag == L"widgetsettings") wd.SetNamedValue(L"focus", JsonValue::CreateNumberValue((double)box));
                d.SetNamedValue(L"widgets", wd);
                auto send = g.send;
                g.window.DispatcherQueue().TryEnqueue([d, send, to, find]
                    {
                        Guarded(L"another window", [&] {
                            UseState u(to);
                            ShowIn(d, true, send);
                            if (!find.empty() && g.window && g.page == L"widgetsettings")
                                OpenFound({ g.page, find, L"", false });
                        });
                    });
                return;
            }
            if (!IsFace(tag)) GoTo(tag);
        }

        // The gallery's tiles: Add, or to the sidebar; the picture's clip plays while pointed at.
        void WireTiles(mux::FrameworkElement const& root)
        {
            for (auto const& k : kWKinds)
            {
                std::wstring kind = k.kind;
                if (auto b = Find<muxc::Button>(root, L"GalAdd_" + kind))
                    b.Click(Here([kind](auto&&, auto&&) { Send(L"widget", 0, L"add", JsonValue::CreateStringValue(kind), false); }));
                if (auto b = Find<muxc::Button>(root, L"GalSide_" + kind))
                    b.Click(Here([kind](auto&&, auto&&) { SendCmd(L"dbx.side.add." + kind, 0); }));
                if (auto pic = Find<muxc::Grid>(root, L"GalPic_" + kind)) WireClip(root, pic, Find<mux::FrameworkElement>(root, L"Clip_w_" + kind));
            }
        }

        void WireGallery(mux::FrameworkElement const& root)
        {
            WireTiles(root);
            OnSwitch(root, L"GalSidebar", [](bool on)
                {
                    bool now = g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedObject(L"sidebar", JsonObject()).GetNamedBoolean(L"on", false);
                    if (on != now) SendCmd(L"dbx.side.toggle", 0);
                });
            if (auto b = Find<muxc::Button>(root, L"GalManage")) b.Click(Here([](auto&&, auto&&) { OpenFace(L"widgets"); }));
        }

        void WireBoxFace(mux::FrameworkElement const& root)
        {
            double id = (double)g.faceBox;
            std::wstring n = std::to_wstring(g.faceBox);
            WireBoxCards(root, id);
            auto btn = [&](const wchar_t* name, std::wstring cmd)
            {
                if (auto b = Find<muxc::Button>(root, name)) b.Click(Here([cmd, id](auto&&, auto&&) { SendCmd(cmd, id); }));
            };
            btn(L"BsAddTab", L"dbx.addtab");
            btn(L"BsSplit", L"dbx.detachtab");
            btn(L"BsRemoveTab", L"dbx.removetab");
            btn(L"BsCopy", L"dbx.copystyle");
            btn(L"BsPaste", L"dbx.pastestyle");
            btn(L"BsFolderUp", L"dbx.folderup");
            btn(L"BsFolderChange", L"dbx.fbchange");
            btn(L"BsFolderOpen", L"dbx.folderexplore");
            WireColor(root, L"BsTabColor", []() -> JsonObject
                {
                    auto o = FaceBoxData();
                    if (!o) return JsonObject();
                    auto tabs = o.GetNamedArray(L"tabs", JsonArray());
                    auto active = (uint32_t)o.GetNamedNumber(L"active", 0);
                    return active < tabs.Size() ? tabs.GetObjectAt(active) : JsonObject();
                }, L"color", [id](std::wstring v) { Send(L"box", id, L"tabColor", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"BsPage", [id](std::wstring v) { if (!v.empty()) SendCmd(L"dbx.pagebox:" + v, id); });
            OnCombo(root, L"BsView", [id](std::wstring v)
                {
                    auto o = FaceBoxData();
                    if (!v.empty() && o && v != std::wstring(o.GetNamedString(L"view", L"").c_str())) SendCmd(L"dbx.view:" + v, id);
                });
            if (auto b = Find<muxc::Button>(root, L"BsViewAll"))
                b.Click(Here([id](auto&&, auto&&)
                    {
                        if (auto o = FaceBoxData()) SendCmd(L"dbx.allview:" + std::wstring(o.GetNamedString(L"view", L"").c_str()), id);
                    }));
            if (auto c = Find<muxc::ComboBox>(root, L"BsSortBy"))
            {
                SmoothAll(c);
                c.SelectionChanged(Here([id](auto&& s, auto&&)
                    {
                        auto c = s.template as<muxc::ComboBox>();
                        std::wstring v = Tag(c, L"");
                        if (v.empty() || g.wiring) return;
                        SendCmd(L"sort." + v, id);
                        // (A command, not a setting: the list goes back to "Choose".)
                        c.DispatcherQueue().TryEnqueue(Here([w = winrt::make_weak(c)] { if (auto c = w.get()) c.SelectedIndex(-1); }));
                    }));
            }
            for (auto what : { L"position", L"size", L"icons", L"tabs" })
                OnSwitch(root, std::wstring(L"BsLock_") + what, [id, what = std::wstring(what)](bool on)
                    {
                        auto o = FaceBoxData();
                        if (o && on != o.GetNamedObject(L"locks", JsonObject()).GetNamedBoolean(what, false)) SendCmd(L"dbx.lock:" + what, id);
                    });
            OnToggle(root, L"Stay" + n, L"box", L"stayVisible", id);
            OnToggle(root, L"KeepOpen" + n, L"box", L"keepOpen", id);
            OnToggle(root, L"BsAz", L"box", L"az", id);
            OnSwitch(root, L"BsNewHere", [id](bool on)
                {
                    auto o = FaceBoxData();
                    if (o && on != o.GetNamedBoolean(L"newHere", false)) SendCmd(L"dbx.newhere", id);
                });
            WireRuleCards(root);
            if (auto b = Find<muxc::Button>(root, L"BsAddRule"))
                b.Click(Here([](auto&&, auto&&)
                    {
                        if (auto o = FaceBoxData()) Send(L"rules", 0, L"add", JsonValue::CreateNumberValue(o.GetNamedNumber(L"tabId", 0)), false);
                    }));
            WireColor(root, L"Tint" + n, ItemOwner(false, id), L"tint", [id](std::wstring v) { Send(L"box", id, L"tint", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"Blend" + n, [id](std::wstring v) { Send(L"box", id, L"blend", JsonValue::CreateStringValue(v)); });
            OnSlider(root, L"BlendS" + n, [id](double v) { Send(L"box", id, L"blendStrength", JsonValue::CreateNumberValue(v / 100.0)); },
                     [id] { Send(L"box", id, L"blendStrength", JsonValue::CreateNullValue(), false); });
            WireBoxLook(root, id);
            if (auto b = Find<muxc::Primitives::ButtonBase>(root, L"BsAll")) b.Click(Here([](auto&&, auto&&) { OpenFace(L"boxes"); }));
        }


        // The rules' cards shown (the Sorting rules page's, or Box settings' for its tab).
        void WireRuleCards(mux::FrameworkElement const& root)
        {
            for (auto const& rv : g.data.GetNamedObject(L"sorting", JsonObject()).GetNamedArray(L"rules", JsonArray()))
            {
                double id = rv.GetObject().GetNamedNumber(L"id");
                std::wstring rp = L"R" + std::to_wstring((long long)id);
                OnToggle(root, rp + L"On", L"rules", L"enabled", id);
                OnCombo(root, rp + L"Kind", [id](std::wstring v) { Send(L"rules", id, L"kind", JsonValue::CreateStringValue(v)); });
                OnCombo(root, rp + L"Op", [id](std::wstring v) { Send(L"rules", id, L"op", JsonValue::CreateStringValue(v)); });
                OnText(root, rp + L"Val", L"rules", id, L"value");
                if (auto nb = Find<muxc::NumberBox>(root, rp + L"Val"))
                    nb.ValueChanged(Here([id](muxc::NumberBox const& s, muxc::NumberBoxValueChangedEventArgs const& e)
                    {
                        if (g.wiring) return;
                        // (Emptied: what it was.)
                        if (std::isnan(e.NewValue())) { if (!std::isnan(e.OldValue())) s.Value(e.OldValue()); return; }
                        Send(L"rules", id, L"value", JsonValue::CreateStringValue(Num(e.NewValue())));
                    }));
                OnCombo(root, rp + L"Target", [id](std::wstring v) { Send(L"rules", id, L"target", JsonValue::CreateNumberValue(_wtof(v.c_str()))); });
                OnClick(root, rp + L"Up", L"rules", id, L"up");
                OnClick(root, rp + L"Down", L"rules", id, L"down");
                OnConfirm(root, rp + L"Del", L"askDeleteRule", L"askDeleteRuleBody", L"okDelete", L"undoneRule", [id] { Send(L"rules", id, L"delete", JsonValue::CreateBooleanValue(true), false); });
            }
        }

        // The shown page's body (its cards), if a page is shown.
        mux::FrameworkElement ShownBody()
        {
            auto root = g.window ? g.window.Content().try_as<mux::FrameworkElement>() : nullptr;
            auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr };
            auto page = nav ? nav.Content().try_as<mux::FrameworkElement>() : nullptr;
            return page ? Find<mux::FrameworkElement>(page, L"PageBody") : nullptr;
        }

        // A group opening: its cards, made now from the page's markup (a closed group has none
        // there, see Group), unless it was made open with the page. A group closed and opened
        // again has them made anew: what they show may have changed meanwhile.
        void ForgetGroupCtls(const std::wstring& expName)
        {
            if (expName.size() <= 3 || expName.compare(expName.size() - 3, 3, L"Exp") != 0) return;
            std::wstring prefix = expName.substr(0, expName.size() - 3);
            auto matches = [&](const std::wstring& n)
            {
                return n.size() > prefix.size() && n.compare(0, prefix.size(), prefix) == 0 && !iswdigit(n[prefix.size()]);
            };
            std::erase_if(g_sliders, [&](auto const& kv) { return matches(kv.first); });
            std::erase_if(g_colors, [&](ColorCtl const& c) { return matches(c.name); });
        }

        void FillGroup(muxc::Expander const& ex)
        {
            SmoothSoon();
            std::wstring name = ex.Name().c_str();
            auto now = ex.Content().try_as<mux::FrameworkElement>();
            bool lazy = now && now.Name() == name + L"Lazy";
            bool stale = now && winrt::unbox_value_or<winrt::hstring>(now.Tag(), L"") == L"stale";
            if (!lazy && !stale) return;
            double t0 = NowMs();
            std::wstring x = PageXaml(CurrentPage(), false);
            const std::wstring head = L"</Expander.Header>";
            size_t at = x.find(L"x:Name=\"" + name + L"\"");
            size_t from = at == std::wstring::npos ? at : x.find(head, at);
            size_t to = from == std::wstring::npos ? from : x.find(L"</Expander>", from);  // (no group holds another)
            if (to == std::wstring::npos) return;
            from += head.size();
            std::wstring body = x.substr(from, to - from);
            if (body.rfind(L"<StackPanel>", 0) != 0) return;  // (closed in the markup still)
            body.insert(11, L" xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" xmlns:x=\"http://schemas.microsoft.com/winfx/2006/xaml\"");
            auto cards = LoadXaml(body);
            // (Its controls' first events are not changes, as a page's are not: see Build.)
            struct WiringGuard { bool armed = true; ~WiringGuard() { if (armed) g.wiring = g.fillPending > 0; } } wireGuard;
            g.wiring = true;
            if (now)
                std::erase_if(g.lazyRoots, [&](auto const& w) { auto r = w.get(); return !r || r == now; });
            else
                std::erase_if(g.lazyRoots, [](auto const& w) { return !w.get(); });
            ForgetGroupCtls(name);
            Replace(now, [&] { ex.Content(cards); });
            g.lazyRoots.push_back(winrt::make_weak(cards));
            long long id = 0;
            if (swscanf_s(name.c_str(), L"Box%lld", &id) == 1) WireBoxCards(cards, (double)id);
            if (auto shownBody = ShownBody())
                if (double w = shownBody.ActualWidth(); w > 0 && w < kReflowFrom) Reflow(ex, w);
            PaintNums();
            PaintColors();
            g.shownXaml = std::move(x);
            // (Changes count again once every pending group's cards are in; should they never be, in a moment.)
            int gen = g.fillGen;
            ++g.fillPending;
            auto ran = std::make_shared<bool>(false);
            auto done = [gen, ran]
            {
                if (*ran) return;
                *ran = true;
                if (g.fillGen != gen) return;
                if (g.fillPending > 0) --g.fillPending;
                if (g.fillPending == 0) g.wiring = false;
            };
            cards.Loaded(Here([done](auto&& sender, auto&&)
                {
                    sender.template as<mux::FrameworkElement>().DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, done);
                }));
            if (g.fillTimer) g.fillTimer.Stop();
            auto t = g.window.DispatcherQueue().CreateTimer();
            t.IsRepeating(false);
            t.Interval(std::chrono::milliseconds(1500));
            t.Tick(Here([gen](auto&& s, auto&&)
                {
                    s.template as<winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer>().Stop();
                    if (g.fillGen != gen) return;
                    g.fillPending = 0;
                    g.wiring = false;
                }));
            t.Start();
            g.fillTimer = t;
            wireGuard.armed = false;
            if (Timing()) Log(L"settings timing: group %s made in %.1f ms (%zu chars)", name.c_str(), NowMs() - t0, body.size());
        }

        // A group's opening and closing: kept in `open` (a page made again keeps it so); its
        // cards are made as it opens.
        void WireGroup(mux::FrameworkElement const& root, const std::wstring& name, std::set<long long>* open, long long key)
        {
            auto ex = Find<muxc::Expander>(root, name);
            if (!ex) return;
            ex.Expanding(Here([open, key](muxc::Expander const& s, auto&&)
                {
                    open->insert(key);
                    Guarded(L"a group's cards", [&] { FillGroup(s); });
                }));
            ex.Collapsed(Here([open, key, name](muxc::Expander const& s, auto&&)
                {
                    open->erase(key);
                    // Its cards stay while it closes, and are made anew if it opens again; the
                    // page's markup has none of them now.
                    if (auto c = s.Content().try_as<mux::FrameworkElement>())
                    {
                        c.Tag(winrt::box_value(L"stale"));
                        std::erase_if(g.lazyRoots, [&](auto const& w) { auto r = w.get(); return !r || r == c; });
                    }
                    ForgetGroupCtls(name);
                    if (!g.wiring && g.builtPage == g.page) Guarded(L"a group closing", [] { g.shownXaml = PageXaml(CurrentPage(), false); });
                }));
        }


        void WireWelcome(mux::FrameworkElement const& root)
        {
            auto apply = Find<muxc::Button>(root, L"SetupApply");
            if (!apply) return;
            for (auto c : kLayouts)
                if (auto radio = Find<muxc::RadioButton>(root, L"Start_" + std::wstring(c.id)))
                    radio.Checked(Here([apply, c](auto&&, auto&&) {
                        g.setup.layout = c.id;
                        apply.IsEnabled(true);
                    }));
            auto look = g.data.GetNamedObject(L"look", JsonObject());
            for (auto const& v : look.GetNamedArray(L"presets", JsonArray()))
            {
                std::wstring id = v.GetObject().GetNamedString(L"id").c_str();
                if (auto b = Find<muxc::Button>(root, L"Preset_" + id))
                {
                    g_presets.emplace_back(id, b);
                    b.Click(Here([id](auto&&, auto&&) {
                        auto current = g.data.GetNamedObject(L"look", JsonObject()).GetNamedString(L"preset", L"");
                        g.setup.preset = g.setup.preset == id || current == id ? L"" : id;
                        PaintPresets();
                    }));
                }
            }
            PaintPresets();
            for (auto id : kStarters)
                if (auto b = Find<muxc::CheckBox>(root, L"Add_" + std::wstring(id)))
                    b.Click(Here([id](auto&& sender, auto&&) {
                        if (sender.template as<muxc::CheckBox>().IsChecked().Value()) g.setup.widgets.insert(id);
                        else g.setup.widgets.erase(id);
                    }));
            apply.Click(Here([](auto&& sender, auto&&) {
                if (g.setup.layout.empty() || !g.window) return;
                sender.template as<muxc::Button>().IsEnabled(false);
                JsonObject choices;
                choices.SetNamedValue(L"layout", JsonValue::CreateStringValue(g.setup.layout));
                choices.SetNamedValue(L"preset", JsonValue::CreateStringValue(g.setup.preset));
                JsonArray widgets;
                for (auto id : kStarters)
                    if (g.setup.widgets.count(id)) widgets.Append(JsonValue::CreateStringValue(id));
                choices.SetNamedValue(L"widgets", widgets);
                FlushWaiting();
                Send(L"setup", 0, L"apply", choices, false);
                CloseSoon(g.window);
            }));
        }

        // Groups that stay open (or closed) as they were left, while Settings is open.
        void RememberGroups(mux::FrameworkElement const& root, std::initializer_list<const wchar_t*> names)
        {
            for (auto name : names)
                if (auto ex = Find<muxc::Expander>(root, name))
                {
                    ex.Expanding(Here([name](auto&&, auto&&) { g.lookGroups.insert(name); }));
                    ex.Collapsed(Here([name](auto&&, auto&&) { g.lookGroups.erase(name); }));
                }
        }

        // The window's own look (Appearance › Settings window).
        void WireWindowLook(mux::FrameworkElement const& root)
        {
            RememberGroups(root, { L"WindowColorsGrp", L"WindowOutlineGrp" });
            OnCombo(root, L"WinTheme", [](std::wstring v) { Send(L"window", 0, L"theme", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"WinBackdrop", [](std::wstring v) { Send(L"window", 0, L"backdrop", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"WinPalette", [](std::wstring v) { Send(L"window", 0, L"palette", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"WinPaletteAccent", [](std::wstring v) { Send(L"window", 0, L"paletteAccent", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"WinDarkFlavor", [](std::wstring v) { Send(L"window", 0, L"darkFlavor", JsonValue::CreateStringValue(v)); });
            for (auto role : kWindowRoles)
                WireColor(root, std::wstring(L"WinColor_") + role, [] { return g.data.GetNamedObject(L"window", JsonObject()).GetNamedObject(L"own", JsonObject()); }, role,
                    [role](std::wstring v) { Send(L"window", 0, role, JsonValue::CreateStringValue(v)); },
                    [role]
                    {
                        // (From the color the scheme gives it: the menus' role names.)
                        auto c = g.data.GetNamedObject(L"window", JsonObject()).GetNamedValue(L"colors", JsonValue::CreateNullValue());
                        if (c.ValueType() != JsonValueType::Object) return std::wstring();
                        auto o = c.GetObject();
                        std::wstring r = role;
                        std::wstring v = o.GetNamedString(r == L"check" ? L"accent" : r == L"separator" ? L"line" : role, L"").c_str();
                        return v.empty() ? std::wstring(o.GetNamedString(L"bg", L"").c_str()) : v;
                    });
            OnSlider(root, L"WinOutline", [](double v) { Send(L"window", 0, L"outline", JsonValue::CreateNumberValue(v)); });
            WireColor(root, L"WinOutlineColor", [] { return g.data.GetNamedObject(L"window", JsonObject()); }, L"outlineColor",
                      [](std::wstring v) { Send(L"window", 0, L"outlineColor", JsonValue::CreateStringValue(v)); },
                      [] { return std::wstring(g.data.GetNamedObject(L"window", JsonObject()).GetNamedString(L"outlineRgb", L"").c_str()); });
            WireColor(root, L"WinAccent", [] { return g.data.GetNamedObject(L"window", JsonObject()); }, L"accent",
                      [](std::wstring v) { Send(L"window", 0, L"accent", JsonValue::CreateStringValue(v)); });
        }

        void Wire(mux::FrameworkElement const& root)
        {
            g_sliders.clear();
            g_colors.clear();
            g_presets.clear();
            // (The Selection and Menus samples: made again by their own pages' wiring.)
            g_sel = nullptr;
            g_menuPreview.reset();
            PaintAppearanceSample(root);
            WireReflow(root);
            WireClip(root, Find<mux::FrameworkElement>(root, L"ClipG_hero"), Find<mux::FrameworkElement>(root, L"Clip_hero"), true);
            if (auto b = Find<muxc::Button>(root, L"GoEffects"))
                b.Click(Here([](auto&&, auto&&)
                {
                    g.focusExp = g.page == L"pages" ? L"PageEffectsGrp" : L"DesktopEffectsGrp";
                    g.lookGroups.insert(g.focusExp);
                    GoTo(L"touches");
                }));
            if (auto b = Find<muxc::Button>(root, L"GoBoxLooks")) b.Click(Here([](auto&&, auto&&) { GoTo(L"look"); }));
            WireFind(root);
            WireUndoBar(root);
            if (auto nav = Find<muxc::NavigationView>(root, L"Nav"))
            {
                // The pane closed by its button (to icons) stays so, in this window and the next.
                // (Closed by the window getting narrow: not the user's choice, not kept.)
                if (!IsFace(g.page) && PaneKeptClosed()) nav.IsPaneOpen(false);
                nav.PaneClosed([](muxc::NavigationView const& n, auto&&) { if (n.DisplayMode() == muxc::NavigationViewDisplayMode::Expanded) KeepPaneClosed(true); });
                nav.PaneOpened([](muxc::NavigationView const& n, auto&&) { if (n.DisplayMode() == muxc::NavigationViewDisplayMode::Expanded) KeepPaneClosed(false); });
                // One line above Report a bug and About: ours, unless WinUI shows its own
                // there (a pane made with its items past the bottom). Both showed, a double line.
                nav.Loaded(Here([](auto&& sender, auto&&)
                {
                    Guarded(L"the pane's footer line", [&]
                    {
                        auto nav = sender.template as<muxc::NavigationView>();
                        auto theirs = FindNamed(nav, L"VisualItemsSeparator").try_as<mux::UIElement>();
                        auto ours = nav.FooterMenuItems().Size() ? nav.FooterMenuItems().GetAt(0).try_as<muxc::NavigationViewItemSeparator>() : nullptr;
                        if (!theirs || !ours) return;
                        auto fit = [weakOurs = winrt::make_weak(ours)](mux::DependencyObject const& t, mux::DependencyProperty const&)
                        {
                            bool shown = t.as<mux::UIElement>().Visibility() == mux::Visibility::Visible;
                            if (auto o = weakOurs.get()) o.Visibility(shown ? mux::Visibility::Collapsed : mux::Visibility::Visible);
                        };
                        theirs.RegisterPropertyChangedCallback(mux::UIElement::VisibilityProperty(), fit);
                        fit(theirs, nullptr);
                    });
                }));
                nav.ItemInvoked(Here([](auto&& sender, muxc::NavigationViewItemInvokedEventArgs const& e)
                {
                    auto item = e.InvokedItemContainer().try_as<muxc::NavigationViewItem>();
                    if (g.wiring || !item || winrt::unbox_value_or<winrt::hstring>(item.Tag(), L"") != L"searchlook") return;
                    auto nav = sender.template as<muxc::NavigationView>();
                    nav.DispatcherQueue().TryEnqueue(Here([weak = winrt::make_weak(nav)]
                    {
                        auto n = weak.get();
                        if (!n || !n.IsLoaded()) return;
                        if (g.page == L"search" && g.builtPage == g.page)
                        {
                            if (auto page = n.Content().try_as<mux::FrameworkElement>())
                                if (auto head = Find<mux::FrameworkElement>(page, L"SearchAppearanceHead"))
                                    BringToTop(head);
                            return;
                        }
                        g.focusExp = L"SearchAppearanceHead";
                        GoTo(L"searchlook");
                    }));
                }));
                nav.SelectionChanged(Here([](auto&& sender, muxc::NavigationViewSelectionChangedEventArgs const& e)
                {
                    if (g.wiring) return;
                    auto it = e.SelectedItem().try_as<muxc::NavigationViewItem>();
                    if (!it) return;
                    std::wstring tag = winrt::unbox_value_or<winrt::hstring>(it.Tag(), L"").c_str();
                    if (tag.empty()) return;
                    auto previous = g.page == tag ? g.builtPage : g.page;
                    NoteVisit(tag);
                    g.page = tag;
                    auto nav = sender.template as<muxc::NavigationView>();
                    nav.DispatcherQueue().TryEnqueue(Here([nav = winrt::make_weak(nav), previous]
                    {
                        if (auto n = nav.get(); n && n.IsLoaded())
                        {
                            Guarded(L"navigation highlight", [&] { ClearStaleNavHighlight(n, previous); });
                            Guarded(L"another page", [] { SwitchPage(); });
                        }
                    }));
                }));
                auto groupOf = [](muxc::NavigationViewItemBase const& it)
                {
                    std::wstring n = it ? it.Name().c_str() : L"";
                    return n.rfind(L"Grp_", 0) == 0 ? n.substr(4) : std::wstring();
                };
                nav.Expanding(Here([groupOf](auto&&, muxc::NavigationViewItemExpandingEventArgs const& e)
                    {
                        if (auto id = groupOf(e.ExpandingItemContainer()); !id.empty()) g.openGroups.insert(id);
                    }));
                nav.Collapsed(Here([groupOf](auto&&, muxc::NavigationViewItemCollapsedEventArgs const& e)
                    {
                        if (auto id = groupOf(e.CollapsedItemContainer()); !id.empty()) g.openGroups.erase(id);
                    }));
            }
            const auto& p = g.page;
            // (Gone to another page from the tour: done with it.)
            if (p == L"home")
            {
                for (auto const& t : kTiles)
                    WireClip(root, Find<mux::FrameworkElement>(root, L"TileG_" + std::wstring(t.page)), Find<mux::FrameworkElement>(root, L"Clip_t_" + std::wstring(t.page)), false,
                             Find<muxc::Button>(root, L"Tile_" + std::wstring(t.page)));
                WireClip(root, Find<mux::FrameworkElement>(root, L"TileG_blend"), Find<mux::FrameworkElement>(root, L"Clip_t_blended"), false,
                         Find<muxc::Button>(root, L"Tile_blend"));
                WireHome(root);
                if (auto tiles = Find<muxc::VariableSizedWrapGrid>(root, L"Tiles"))
                    tiles.SizeChanged(Here([](winrt::Windows::Foundation::IInspectable const& s, mux::SizeChangedEventArgs const& e)
                        {
                            auto w = s.as<muxc::VariableSizedWrapGrid>();
                            double width = e.NewSize().Width;
                            // (Three to a row at most: a larger window makes them larger, not more.)
                            int n = width >= 840 ? 3 : width >= 480 ? 2 : 1;
                            double item = std::floor(width / n);
                            if (std::abs(w.ItemWidth() - item) > 0.5) w.ItemWidth(item);
                            // The tile has an 8 DIP gap and 1 DIP stroke on each side.
                            // Under the picture, room for the longest text at this width.
                            auto tall = [](std::wstring const& text, double size, double line, bool strong, double across)
                            {
                                muxc::TextBlock b;
                                b.Text(winrt::hstring(Unesc(text)));
                                b.FontSize(size);
                                b.LineHeight(line);
                                if (strong) b.FontWeight(winrt::Microsoft::UI::Text::FontWeights::SemiBold());
                                b.TextWrapping(mux::TextWrapping::Wrap);
                                b.MaxLines(2);
                                b.Measure({ (float)std::max(40.0, across), std::numeric_limits<float>::infinity() });
                                return (double)b.DesiredSize().Height;
                            };
                            double text = 0;
                            for (auto const& t : kTiles)
                                // (Beside the title: its margins, and a switch or a count and an arrow.)
                                text = std::max(text, tall(Str(t.title), 14, 20, true, item - 10 - 24 - (t.scope ? 48 : 60)) + tall(Str(t.desc), 12, 16, false, item - 10 - 28));
                            double height = std::ceil((item - 10) * 9 / 16 + 10 + 10 + 2 + 12 + text);
                            if (std::abs(w.ItemHeight() - height) > 0.5) w.ItemHeight(height);
                        }));
                // Home: tiles open their page; switches; quick actions.
                for (auto const& t : kTiles)
                {
                    std::wstring tag = t.page;
                    if (auto b = Find<muxc::Button>(root, L"Tile_" + tag))
                        b.Click(Here([tag](auto&&, auto&&) { GoTo(tag); }));
                    if (t.scope) OnToggle(root, L"HomeT_" + tag, t.scope, t.key);
                }
                OnClick(root, L"HomeSort", L"sorting", 0, L"now");
                if (auto b = Find<muxc::Button>(root, L"HomeSetupRun"))
                    b.Click(Here([](auto&&, auto&&) { OpenFace(L"welcome"); }));
                if (auto b = Find<muxc::Button>(root, L"HomeSetupLater"))
                    b.Click(Here([](auto&&, auto&&) { Send(L"app", 0, L"setupOffered", JsonValue::CreateStringValue(L"later"), false); }));
                OnClick(root, L"HomeSave", L"saved", 0, L"now");
                OnClick(root, L"HomeUpdate", L"update", 0, L"install");
                if (auto b = Find<muxc::Button>(root, L"HomeRules")) b.Click(Here([](auto&&, auto&&) { GoTo(L"rules"); }));
            }
            else if (p == L"widgetsettings")
                WireWidgetCards(root, (double)g.faceWidget);
            else if (p == L"widgets" || p == L"sidebar")
            {
                RememberGroups(root, { L"SideShapeGrp", L"SideSizeGrp" });
                WireWidgets(root);
                if (auto b = Find<muxc::Button>(root, L"GoSidebar")) b.Click(Here([](auto&&, auto&&) { GoTo(L"sidebar"); }));
                if (auto b = Find<muxc::Button>(root, L"OpenGallery")) b.Click(Here([](auto&&, auto&&) { OpenFace(L"gallery"); }));
            }
            else if (p == L"welcome")
                WireWelcome(root);
            else if (p == L"boxsettings")
                WireBoxFace(root);
            else if (p == L"gallery")
                WireGallery(root);
            else if (p == L"general" || p == L"updates" || p == L"locks" || p == L"privacy" || p == L"about")
            {
                // General / Updates / Locks / Privacy / About
                OnToggle(root, L"ExWheel", L"extras", L"ctrlWheel");
                OnToggle(root, L"Autostart", L"app", L"autostart");
                if (auto b = Find<muxc::Button>(root, L"RunSetup")) b.Click(Here([](auto&&, auto&&) { OpenFace(L"welcome"); }));
                OnCombo(root, L"RightClick", [](std::wstring v) { Send(L"extras", 0, L"rightClick", JsonValue::CreateStringValue(v)); });
                OnToggle(root, L"ExplorerMenus", L"app", L"explorerMenus");
                OnConfirm(root, L"IconCache", L"askIconCache", L"askIconCacheBody", L"okRebuild", nullptr, [] { Send(L"app", 0, L"rebuildIcons", JsonValue::CreateBooleanValue(true), false); });
                OnToggle(root, L"UpdateAuto", L"update", L"auto");
                WireBeta(root);
                OnClick(root, L"UpdateNow", L"update", 0, L"now");
                OnClick(root, L"UpdateInstall", L"update", 0, L"install");
                OnToggle(root, L"LockAll", L"app", L"lockAll");
                OnToggle(root, L"HideDbl", L"hide", L"doubleClick");
                OnToggle(root, L"Privacy", L"app", L"privacy");
                OnToggle(root, L"PrivacyMenu", L"app", L"privacyMenu");
                OnToggle(root, L"PrivacyNames", L"app", L"privacyNames");
                OnToggle(root, L"PrivacyTitles", L"app", L"privacyTitles");
                OnToggle(root, L"PrivacyPlace", L"app", L"privacyPlace");
                for (auto const& pk : kPrivateKinds) OnToggle(root, pk.control, L"app", pk.key);
                OnCombo(root, L"Language", [](std::wstring v) { Send(L"app", 0, L"language", JsonValue::CreateStringValue(v)); });
                OnClick(root, L"Disable", L"app", 0, L"disable");
                OnToggle(root, L"Telemetry", L"telemetry", L"on");
                if (auto b = Find<muxc::Button>(root, L"TelemetrySent"))
                    b.Click(Here([](auto&& sender, auto&&)
                        {
                            muxc::TextBlock text;
                            text.Text(g.data.GetNamedObject(L"telemetry", JsonObject()).GetNamedString(L"payload", L""));
                            text.FontFamily(mux::Media::FontFamily(L"Cascadia Mono, Consolas"));
                            text.IsTextSelectionEnabled(true);
                            text.TextWrapping(mux::TextWrapping::Wrap);
                            text.MaxWidth(420);
                            muxc::Flyout fl;
                            fl.Placement(muxc::Primitives::FlyoutPlacementMode::Bottom);
                            fl.Content(text);
                            fl.ShowAt(sender.template as<muxc::Button>());
                        }));
            }
            else if (p == L"bug")
            {
                // Report a bug
                if (auto b = Find<muxc::Button>(root, L"BugForm"))
                    b.Click(Here([](auto&&, auto&&)
                        {
                            auto url = BugUrl();
                            Log(L"settings: bug form %s", url.c_str());
                            ShellExecuteW(nullptr, L"open", url.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
                        }));
                if (auto b = Find<muxc::Button>(root, L"BugLogs"))
                    b.Click(Here([](auto&&, auto&&)
                        {
                            auto dir = LogsDir();
                            if (!dir.empty()) ShellExecuteW(nullptr, L"open", dir.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
                        }));
            }
            else if (p == L"boxes")
            {
                for (auto const& bx : g.data.GetNamedArray(L"boxes", JsonArray()))
                {
                    long long id = (long long)bx.GetObject().GetNamedNumber(L"id");
                    for (auto const& item : bx.GetObject().GetNamedArray(L"tabs", JsonArray()))
                    {
                        long long tabId = (long long)item.GetObject().GetNamedNumber(L"id");
                        if (auto b = Find<muxc::Button>(root, L"BoxOpen" + std::to_wstring(tabId)))
                            b.Click(Here([id, tabId](auto&&, auto&&) {
                                Send(L"cmd", (double)id, L"dbx.boxsettings", JsonValue::CreateNumberValue((double)tabId), false);
                            }));
                    }
                }
            }
            else if (p == L"window")
                WireWindowLook(root);
            else if (p == L"style")
                WireStyle(root);
            else if (p == L"look")
            {
                g.lookRoot = winrt::make_weak(root);
                for (auto const& pv : g.data.GetNamedObject(L"look", JsonObject()).GetNamedArray(L"presets", JsonArray()))
                {
                    std::wstring id = pv.GetObject().GetNamedString(L"id").c_str();
                    if (auto b = Find<muxc::Button>(root, L"Preset_" + id))
                    {
                        g_presets.emplace_back(id, b);
                        b.Click(Here([id](auto&&, auto&&) { FlushWaiting(); Send(L"look", 0, L"preset", JsonValue::CreateStringValue(id), false); }));
                    }
                }
                for (auto choice : kTabChoices)
                    if (auto b = Find<muxc::Button>(root, std::wstring(L"TabPick_") + choice.id))
                        b.Click(Here([choice](auto&&, auto&&)
                        {
                            auto style = JsonValue::CreateStringValue(choice.id);
                            g.data.GetNamedObject(L"tabs").SetNamedValue(L"style", style);
                            PaintBoxSample();
                            Send(L"tabs", 0, L"style", style);
                        }));
                RememberGroups(root, { L"LookSurface", L"LookTitles", L"LookControls" });
                if (auto b = Find<muxc::Button>(root, L"GoBoxes")) b.Click(Here([](auto&&, auto&&) { GoTo(L"boxes"); }));
                WireColor(root, L"BoxPalette", [] { return g.data.GetNamedObject(L"look"); }, L"palettePick",
                    [](std::wstring v)
                    {
                        auto lk = g.data.GetNamedObject(L"look"), def = g.data.GetNamedObject(L"default");
                        if (v == L"original")
                        {
                            FlushWaiting();
                            Send(L"default", 0, L"theme", JsonValue::CreateStringValue(v), false);
                            return;
                        }
                        if (v.empty() || IsHex(v))
                        {
                            def.SetNamedValue(L"color", JsonValue::CreateStringValue(v));
                            def.SetNamedValue(L"title", JsonValue::CreateStringValue(L""));
                            lk.SetNamedValue(L"tabAccent", JsonValue::CreateStringValue(L""));
                            PaintBoxSample();
                            Send(L"default", 0, L"color", JsonValue::CreateStringValue(v));
                            return;
                        }
                        for (auto const& pv : g.data.GetNamedObject(L"menu", JsonObject()).GetNamedArray(L"palettes", JsonArray()))
                        {
                            auto palette = pv.GetObject();
                            if (palette.GetNamedString(L"id", L"") != v || !BoxThemeOk(palette)) continue;
                            auto roles = palette.GetNamedObject(L"roles");
                            JsonObject o;
                            o.SetNamedValue(L"color", roles.GetNamedValue(L"bg"));
                            o.SetNamedValue(L"title", roles.GetNamedValue(L"text"));
                            o.SetNamedValue(L"accent", roles.GetNamedValue(L"check", JsonValue::CreateStringValue(L"")));
                            FlushWaiting();
                            Send(L"default", 0, L"theme", o, false);
                            return;
                        }
                    }, [] { return std::wstring(g.data.GetNamedObject(L"default").GetNamedString(L"color", L"").c_str()); });
                auto num = [&](const wchar_t* name, const wchar_t* key, double per, bool surface = false, bool turned = false)
                {
                    OnSlider(root, name, [key, per, surface, turned](double v)
                    {
                        const wchar_t* scope = surface ? L"default" : L"look";
                        auto value = JsonValue::CreateNumberValue(turned || std::wstring_view(key) == L"opacity" ? 1 - v / per : v / per);
                        g.data.GetNamedObject(scope).SetNamedValue(key, value);
                        Send(scope, 0, key, value);
                        PaintPresets(std::wstring_view(key) != L"titleSize");
                    });
                };
                OnCombo(root, L"DefMaterial", [](std::wstring v) { Send(L"default", 0, L"material", JsonValue::CreateStringValue(v)); });
                num(L"DefClear", L"clear", 100, true);
                num(L"DefClearFrost", L"clear", 100, true, true);
                num(L"DefOpacity", L"opacity", 100, true);
                num(L"DefBlur", L"blur", 1, true);
                num(L"LookBand", L"band", 100);
                num(L"LookSize", L"titleSize", 1);
                num(L"LookRadius", L"radius", 1);
                num(L"LookOutlineW", L"outlineW", 1);
                auto combo = [&](const wchar_t* name, const wchar_t* key)
                {
                    OnCombo(root, name, [key](std::wstring v)
                    {
                        if (g.wiring) return;
                        auto value = JsonValue::CreateStringValue(v);
                        g.data.GetNamedObject(L"look").SetNamedValue(key, value);
                        bool bar = std::wstring_view(key) == L"titleBar", edge = std::wstring_view(key) == L"outline";
                        if (bar) g_nums[L"LookBand"].enabled = v == L"band";
                        if (edge) g_nums[L"LookOutlineW"].enabled = v != L"none";
                        if (bar || edge) PaintNums();
                        PaintPresets(bar || edge);
                        Send(L"look", 0, key, value);
                    });
                };
                combo(L"LookBar", L"titleBar");
                combo(L"LookAlign", L"align");
                combo(L"LookFont", L"titleFont");
                combo(L"LookWeight", L"titleWeight");
                combo(L"LookOutline", L"outline");
                OnToggle(root, L"TitlesHover", L"look", L"titlesHover");
                OnToggle(root, L"CompactTitle", L"look", L"compact");
                OnToggle(root, L"TabFill", L"tabs", L"fill");
                OnToggle(root, L"TitleButtons", L"look", L"titleButtons");
                OnToggle(root, L"ButtonsAlways", L"look", L"buttonsAlways");
                OnToggle(root, L"ScrollHover", L"look", L"scrollHover");
                OnConfirm(root, L"LookReset", L"askResetLooks", L"askResetLooksBody", L"okReset", L"undoneLooks", [] { Send(L"look", 0, L"reset", JsonValue::CreateBooleanValue(true), false); });
                OnConfirm(root, L"ApplyAll", L"askApplyAll", L"askApplyAllBody", L"apply", L"undoneApplyAll", [] { Send(L"default", 0, L"applyAll", JsonValue::CreateBooleanValue(true), false); });
                PaintPresets();
            }
            else if (p == L"rules")
            {
                // Sorting rules
                OnClick(root, L"SortNow", L"sorting", 0, L"now");
                OnToggle(root, L"KeepSorted", L"sorting", L"keep");
                OnCombo(root, L"NewTo", [](std::wstring v) { Send(L"sorting", 0, L"newTo", JsonValue::CreateNumberValue(v.empty() ? 0 : _wtof(v.c_str()))); });
                OnClick(root, L"AddRule", L"rules", 0, L"add");
                WireRuleCards(root);
            }
            else if (p == L"tabs")
            {
                OnToggle(root, L"TabHover", L"tabs", L"hoverSwitch");
                OnToggle(root, L"TabCombine", L"tabs", L"combine");
            }
            else if (p == L"touches")
            {
                RememberGroups(root, { L"DesktopEffectsGrp", L"PageEffectsGrp" });
                OnToggle(root, L"PrivacyFade", L"app", L"privacyFade");
                OnToggle(root, L"AboveDim", L"above", L"dim");
                OnToggle(root, L"AzTags", L"az", L"letterTags");
                OnToggle(root, L"PgAnimate", L"pages", L"animate");
                OnToggle(root, L"PgBounce", L"pages", L"bounce");
                OnToggle(root, L"PgShowName", L"pages", L"showName");
                OnToggle(root, L"ExSmooth", L"extras", L"smoothScroll");
                OnToggle(root, L"ExSnap", L"extras", L"snap");
                OnToggle(root, L"ExCount", L"extras", L"dragCount");
            }
            else if (p == L"az")
            {
                OnToggle(root, L"AzBar", L"az", L"letterBar");
                for (auto const& bx : g.data.GetNamedArray(L"boxes", JsonArray()))
                {
                    double id = bx.GetObject().GetNamedNumber(L"id");
                    OnToggle(root, L"Az" + std::to_wstring((long long)id), L"box", L"az", id);
                }
            }
            else if (p == L"peek")
                OnToggle(root, L"ExPeek", L"extras", L"peek");
            else if (p == L"hide")
            {
                OnToggle(root, L"HideDbl", L"hide", L"doubleClick");
                OnToggle(root, L"HideIcons", L"hide", L"icons");
                OnToggle(root, L"HideBoxes", L"hide", L"boxes");
                OnToggle(root, L"HideWidgets", L"hide", L"widgets");
                OnToggle(root, L"HideSidebar", L"hide", L"sidebar");
                OnToggle(root, L"HideSearch", L"hide", L"search");
            }
            else if (p == L"folder")
            {
                auto known = g.data.GetNamedObject(L"folderBoxes", JsonObject()).GetNamedArray(L"known", JsonArray());
                for (uint32_t i = 0; i < known.Size(); i++)
                    if (auto b = Find<muxc::Button>(root, L"FbNew" + std::to_wstring(i)))
                    {
                        winrt::hstring path = known.GetObjectAt(i).GetNamedString(L"path");
                        b.Click(Here([path](auto&&, auto&&) { Send(L"folderbox", 0, L"new", JsonValue::CreateStringValue(path)); }));
                    }
                OnClick(root, L"FbChoose", L"folderbox", 0, L"choose");
                for (auto const& e : g.data.GetNamedObject(L"folderBoxes", JsonObject()).GetNamedArray(L"list", JsonArray()))
                {
                    double id = e.GetObject().GetNamedNumber(L"id");
                    OnClick(root, L"FbChange" + std::to_wstring((long long)id), L"folderbox", id, L"change");
                }
            }
            else if (p == L"above")
            {
                OnCombo(root, L"AboveKey", [](std::wstring v) { Send(L"above", 0, L"hotkey", JsonValue::CreateStringValue(v)); });
                OnCombo(root, L"AboveCorner", [](std::wstring v) { Send(L"above", 0, L"corner", JsonValue::CreateStringValue(v)); });
                OnToggle(root, L"AboveSide", L"above", L"sidebar");
                if (auto b = Find<muxc::Button>(root, L"AboveNow"))
                    b.Click(Here([](auto&&, auto&&)
                    {
                        // The core puts its window in front: let it.
                        AllowSetForegroundWindow(ASFW_ANY);
                        Send(L"above", 0, L"now", JsonValue::CreateBooleanValue(true));
                    }));
            }
            else if (p == L"pages")
            {
                // Desktop pages
                OnToggle(root, L"PgOn", L"pages", L"enabled");
                OnToggle(root, L"PgAlt", L"pages", L"altKeys");
                OnToggle(root, L"PgSwipe", L"pages", L"swipe");
                OnToggle(root, L"PgMiddle", L"pages", L"middleDrag");
                OnToggle(root, L"PgBoth", L"pages", L"bothDrag");
                OnToggle(root, L"PgEdgePull", L"pages", L"edgePull");
                OnToggle(root, L"PgEdgeDrag", L"pages", L"edgeDrag");
                OnToggle(root, L"PgScreenNotice", L"pages", L"screenNotice");
                OnCombo(root, L"PgNewFiles", [](std::wstring v) { Send(L"pages", 0, L"newFiles", JsonValue::CreateStringValue(v)); });
                OnClick(root, L"PgNew", L"pages", 0, L"new");
                for (auto const& e : g.data.GetNamedObject(L"pages", JsonObject()).GetNamedArray(L"list", JsonArray()))
                {
                    double id = e.GetObject().GetNamedNumber(L"id");
                    std::wstring s = std::to_wstring((long long)id);
                    using P = std::pair<const wchar_t*, const wchar_t*>;
                    for (auto [name, key] : { P{ L"PgGo", L"go" }, P{ L"PgRen", L"rename" }, P{ L"PgUp", L"up" }, P{ L"PgDown", L"down" }, P{ L"PgDel", L"delete" } })
                        if (auto b = Find<muxc::Button>(root, name + s))
                            b.Click(Here([key = key, id](auto&&, auto&&) { Send(L"pages", 0, key, JsonValue::CreateNumberValue(id)); }));
                }
            }
            else if (p == L"saved")
            {
                // Saved layouts
                OnClick(root, L"SaveNow", L"saved", 0, L"now");
                OnClick(root, L"ExportAll", L"transfer", 0, L"export");
                OnToggle(root, L"ExportPersonal", L"saved", L"exportPersonal");
                OnClick(root, L"ImportAll", L"transfer", 0, L"import");
                for (const wchar_t* k : { L"list", L"backups" })
                    for (auto const& e : g.data.GetNamedObject(L"saved", JsonObject()).GetNamedArray(k, JsonArray()))
                    {
                        double id = e.GetObject().GetNamedNumber(L"id");
                        std::wstring s = std::to_wstring((long long)id);
                        OnClick(root, L"Restore" + s, L"saved", id, L"restore");
                        if (auto b = Find<muxc::Button>(root, L"RenSaved" + s))
                        {
                            std::wstring name = e.GetObject().GetNamedString(L"name", L"").c_str(), when = e.GetObject().GetNamedString(L"when", L"").c_str();
                            b.Click(Here([id, name, when](auto&&, auto&&)
                                {
                                    JsonObject d;
                                    d.SetNamedValue(L"kind", JsonValue::CreateStringValue(L"text"));
                                    d.SetNamedValue(L"title", JsonValue::CreateStringValue(Unesc(Str(L"renameSavedTitle"))));
                                    d.SetNamedValue(L"value", JsonValue::CreateStringValue(name));
                                    d.SetNamedValue(L"placeholder", JsonValue::CreateStringValue(when));
                                    d.SetNamedValue(L"ok", JsonValue::CreateStringValue(Unesc(Str(L"renameSavedOk"))));
                                    d.SetNamedValue(L"cancel", JsonValue::CreateStringValue(Unesc(Str(L"dlgCancel"))));
                                    ShowDialog(d, [id](JsonObject r)
                                        {
                                            if (r.GetNamedBoolean(L"ok", false)) Send(L"saved", id, L"rename", JsonValue::CreateStringValue(r.GetNamedString(L"value", L"")), false);
                                        });
                                }));
                        }
                        OnConfirm(root, L"DelSaved" + s, L"askDeleteSaved", nullptr, L"okDelete", L"undoneSaved", [id] { Send(L"saved", id, L"delete", JsonValue::CreateBooleanValue(true), false); });
                    }
            }
            else if (p == L"select")
            {
                RememberGroups(root, { L"SelOnGrp", L"SelOverGrp", L"SelShapeGrp", L"SelBandGrp" });
                WireSelect(root);
            }
            else if (p == L"menus")
            {
                WireMenus(root);
                RememberGroups(root, { L"MenuColorsGrp", L"MenuShapeGrp", L"MenuTextGrp", L"MenuSurfaceGrp" });
            }
            else if (p == L"icons")
            {
                RememberGroups(root, { L"IconScopeGrp" });
                WireColor(root, L"IconTint", [] { return g.data.GetNamedObject(L"icons", JsonObject()); }, L"tint", [](std::wstring v) { Send(L"icons", 0, L"tint", JsonValue::CreateStringValue(v)); });
                OnToggle(root, L"IconDesk", L"icons", L"desktop");
                SampleSlider(root, L"IconTintS", L"tintStrength", SampleUnit::Percent);
            }
            else if (p == L"blend")
            {
                RememberGroups(root, { L"BlendScopeGrp", L"BlendRestoreGrp" });
                OnToggle(root, L"IconBlend", L"icons", L"blend");
                OnToggle(root, L"IconDesk", L"icons", L"desktop");
                OnToggle(root, L"IconBlendBoxes", L"icons", L"blendBoxes");
                OnToggle(root, L"IconFullHover", L"icons", L"fullHover");
                OnToggle(root, L"IconFullActive", L"icons", L"fullActive");
                for (auto name : { L"IconBlend", L"IconBlendBoxes" })
                    if (auto toggle = Find<muxc::ToggleSwitch>(root, name))
                        toggle.Toggled(Here([weak = winrt::make_weak(root)](auto&& sender, auto&&) {
                            if (g.page != L"blend" || g.wiring) return;
                            auto t = sender.template as<muxc::ToggleSwitch>();
                            g.data.GetNamedObject(L"icons").SetNamedValue(t.Name() == L"IconBlend" ? L"blend" : L"blendBoxes", JsonValue::CreateBooleanValue(t.IsOn()));
                            if (auto sample = weak.get()) PaintAppearanceSample(sample);
                        }));
                SampleSlider(root, L"IconBlendS", L"blendStrength", SampleUnit::Percent);
            }
            else if (p == L"search")
            {
                // Search
                OnToggle(root, L"SearchField", L"search", L"field");
                OnToggle(root, L"TypeSearch", L"search", L"typeToSearch");
                OnToggle(root, L"SearchResults", L"search", L"results");
                OnToggle(root, L"SearchHideToggle", L"search", L"hideToggle");
                if (auto b = Find<muxc::Button>(root, L"SearchReset"))
                    b.Click(Here([](auto&&, auto&&)
                        {
                            g_undoKey = L"undoneSearch";
                            g_undoIn = g_cur;
                            Send(L"search", 0, L"reset", JsonValue::CreateBooleanValue(true), false);
                        }));
                OnCombo(root, L"SearchPosition", [](std::wstring v) { Send(L"search", 0, L"position", JsonValue::CreateStringValue(v)); });
                RememberGroups(root, { L"SearchSizeGrp", L"SearchSurfaceGrp", L"SearchShapeGrp" });
                OnToggle(root, L"SearchCollapsed", L"search", L"collapsed");
                SampleSlider(root, L"SearchWidth", L"width", SampleUnit::Pixels);
                OnCombo(root, L"SearchSize", [](std::wstring v) { Send(L"search", 0, L"look.size", JsonValue::CreateStringValue(v == L"m" ? L"" : v)); });
                OnToggle(root, L"SearchHint", L"search", L"look.hint");
                OnCombo(root, L"SearchScheme", [](std::wstring v) { Send(L"search", 0, L"look.scheme", JsonValue::CreateStringValue(v)); });
                OnCombo(root, L"SearchStyle", [](std::wstring v) { Send(L"search", 0, L"look.style", JsonValue::CreateStringValue(v)); });
                OnCombo(root, L"SearchSchemeAccent", [](std::wstring v) { Send(L"search", 0, L"look.schemeAccent", JsonValue::CreateStringValue(v)); });
                OnCombo(root, L"SearchMaterial", [](std::wstring v) { Send(L"search", 0, L"look.material", JsonValue::CreateStringValue(v)); });
                SampleSlider(root, L"SearchClear", L"look.clear", SampleUnit::Percent);
                SampleSlider(root, L"SearchClearFrost", L"look.clear", SampleUnit::Transparency);
                SampleSlider(root, L"SearchOpacity", L"look.opacity", SampleUnit::Transparency);
                SampleSlider(root, L"SearchRest", L"look.rest", SampleUnit::Percent);
                OnToggle(root, L"SearchBlur", L"search", L"look.blur");
                SampleSlider(root, L"SearchRound", L"look.radius", SampleUnit::Pixels);
                OnToggle(root, L"SearchShadow", L"search", L"look.shadow");
                OnCombo(root, L"SearchOutline", [](std::wstring v) { Send(L"search", 0, L"look.outline", JsonValue::CreateStringValue(v)); });
                WireColor(root, L"SearchOutlineColor", [] { return g.data.GetNamedObject(L"search", JsonObject()).GetNamedObject(L"look", JsonObject()); }, L"outlineColor",
                          [](std::wstring v) { Send(L"search", 0, L"look.outlineColor", JsonValue::CreateStringValue(v)); },
                          [] { return std::wstring(g.data.GetNamedObject(L"search", JsonObject()).GetNamedObject(L"look", JsonObject()).GetNamedString(L"outlineRgb", L"").c_str()); });
                SampleSlider(root, L"SearchOutlineW", L"look.outlineW", SampleUnit::Pixels);
            }
            else if (p == L"rollup")
            {
                // Roll-up
                OnToggle(root, L"RollEdges", L"rollup", L"edges");
                OnToggle(root, L"RollDbl", L"rollup", L"doubleClick");
                OnCombo(root, L"RollReveal", [](std::wstring v) { Send(L"rollup", 0, L"reveal", JsonValue::CreateStringValue(v)); });
            }
            PaintColors();
        }

        void Build();
        void Update();
        void EndCards(bool keep = true);

        // The new page's cards rise into place as Windows Settings' do: from a little below,
        // quickly at first and then settling (its decelerate curve), fading in at the start.
        // `move` is the frame around `body`: an element with an OpacityTransition (the body) must
        // not have its composition visual taken (WinUI ends the process).
        void Rise(mux::UIElement const& move, mux::UIElement const& body)
        {
            auto vis = mux::Hosting::ElementCompositionPreview::GetElementVisual(move);
            auto comp = vis.Compositor();
            auto a = comp.CreateVector3KeyFrameAnimation();
            auto ease = comp.CreateCubicBezierEasingFunction({ 0.1f, 0.9f }, { 0.2f, 1.0f });
            a.InsertKeyFrame(0.0f, { 0.0f, 120.0f, 0.0f });
            a.InsertKeyFrame(1.0f, { 0.0f, 0.0f, 0.0f }, ease);
            a.Duration(std::chrono::milliseconds(380));
            vis.StartAnimation(L"Translation", a);
            body.Opacity(1.0);
        }

        // Another page: only the page is replaced (the navigation keeps its selection marker
        // gliding to the new entry). As in Windows Settings the title changes at once, the old
        // cards fade out quickly, and then the new ones rise into place (see Rise).
        // The page to show next, made while the one before fades out, and its markup (as
        // `shownXaml`).
        PerWindow<std::wstring> g_nextXaml_;
#define g_nextXaml g_nextXaml_()
        mux::FrameworkElement MakePage(bool anim)
        {
            mux::FrameworkElement page{ nullptr };
            Guarded(L"page XAML", [&]
                {
                    double tm = NowMs();
                    g_nextXaml = PageXaml(CurrentPage(), false);
                    // (Made once: the page coming in is the same markup, invisible at first.)
                    std::wstring x = anim ? Animated(g_nextXaml) : g_nextXaml;
                    double tl = NowMs();
                    page = LoadXaml(x);
                    if (Timing()) Log(L"settings timing: page %s: markup made in %.1f ms, read in %.1f ms", g.page.c_str(), tl - tm, NowMs() - tl);
                });
            return page;
        }

        // A group (or card) opened from the desktop, at the top of the page: all of it in view
        // below its header, not just its edge at the bottom.
        void BringToTop(mux::UIElement const& e)
        {
            mux::BringIntoViewOptions o;
            o.VerticalAlignmentRatio(0.0);
            e.StartBringIntoView(o);
        }

        void ShowPage(mux::FrameworkElement page, bool anim)
        {
            if (!g.window) return;
            auto old = g.window.Content().try_as<mux::FrameworkElement>();
            auto nav = old ? Find<muxc::NavigationView>(old, L"Nav") : muxc::NavigationView{ nullptr };
            if (!nav || !page) return Build();
            auto body = anim ? Find<mux::UIElement>(page, L"PageBody") : mux::UIElement{ nullptr };
            auto move = anim ? Find<mux::UIElement>(page, L"PageMove") : mux::UIElement{ nullptr };
            if (body && move)
            {
                mux::Hosting::ElementCompositionPreview::SetIsTranslationEnabled(move, true);
                mux::Hosting::ElementCompositionPreview::GetElementVisual(move).Properties().InsertVector3(L"Translation", { 0.0f, 120.0f, 0.0f });
            }
            else body = nullptr;
            g.wiring = true;
            ++g.fillGen;
            g.fillPending = 0;
            if (g.fillTimer) { g.fillTimer.Stop(); g.fillTimer = nullptr; }
            EndCards(false);
            g.gone.clear();
            g.lazyRoots.clear();
            g.builtPage = g.page;
            g.movedNames = nullptr;
            g.moved = false;
            g.shownXaml = std::move(g_nextXaml);
            double tp = NowMs();
            Replace(nav.Content(), [&] { nav.Content(page); });
            double tw = NowMs();
            Wire(page);
            if (Timing()) Log(L"settings timing: page %s: put in in %.1f ms, wired in %.1f ms", g.page.c_str(), tw - tp, NowMs() - tw);
            if (!g.focusExp.empty())
            {
                winrt::weak_ref<mux::FrameworkElement> focus{ Find<mux::FrameworkElement>(page, g.focusExp) };
                g.focusExp.clear();
                page.Loaded(Here([focus](auto&& sender, auto&&)
                    {
                        sender.template as<mux::FrameworkElement>().DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, Here([focus]
                            {
                                if (auto f = focus.get()) BringToTop(f);
                            }));
                     }));
            }
            else
                DeferLater(page);
            // (Weak: the page's own handler holding it, or its child, would keep every page
            // switched away from alive.)
            winrt::weak_ref<mux::UIElement> weakBody{ body }, weakMove{ move };
            page.Loaded(Here([weakBody, weakMove](auto&& sender, auto&&)
            {
                // Laid out and still invisible: now it comes in.
                auto body = weakBody.get();
                auto move = weakMove.get();
                if (body && move) Rise(move, body);
                auto page = sender.template as<mux::FrameworkElement>();
                page.DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, Here([]
                    {
                        if (!g.fillPending) g.wiring = false;
                        if (std::exchange(g.changedMeanwhile, false)) Guarded(L"a refresh", [] { Update(); });
                    }));
             }));
        }

        // The page that comes next, waiting for the old one to fade out (see SwitchPage).
#define g_nextPage g.nextPage

        // The core hears which page is shown (the sidebar stays out while its widget's is).
        PerWindow<std::wstring> g_toldPage_;
#define g_toldPage g_toldPage_()
        void TellPage()
        {
            if (g_cur != SettingsState() || g.page == g_toldPage || !g.send) return;
            g_toldPage = g.page;
            JsonObject o;
            o.SetNamedValue(L"scope", JsonValue::CreateStringValue(L"win"));
            o.SetNamedValue(L"key", JsonValue::CreateStringValue(L"page"));
            o.SetNamedValue(L"value", JsonValue::CreateStringValue(g.page));
            g.send(o);
        }

        void SwitchPage()
        {
            SmoothSoon();
            if (!g.window) return;
            TellPage();
            // Picked again while it shows (selection raised twice): nothing to do.
            if (g.page == g.builtPage && !(g.switchTimer && g.switchTimer.IsRunning())) return;
            // Windows' "Animation effects" off: the page just appears.
            BOOL anim = TRUE;
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &anim, 0);
            auto root = g.window.Content().try_as<mux::FrameworkElement>();
            auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr };
            auto shown = nav ? nav.Content().try_as<mux::FrameworkElement>() : mux::FrameworkElement{ nullptr };
            auto oldBody = shown ? Find<mux::UIElement>(shown, L"PageBody") : mux::UIElement{ nullptr };
            if (!anim || !oldBody) return ShowPage(MakePage(anim != FALSE), anim != FALSE);
            // As in Windows Settings: the title at once; the old cards fade out quickly; the new
            // page (made meanwhile) once they are gone.
            if (auto t = Find<muxc::TextBlock>(shown, L"PageTitle")) t.Text(g.data.GetNamedObject(L"strings", JsonObject()).GetNamedString(CurrentPage()->title, CurrentPage()->title));
            mux::ScalarTransition fade;
            fade.Duration(std::chrono::milliseconds(90));
            oldBody.OpacityTransition(fade);
            oldBody.Opacity(0.0);
            if (!g.switchTimer)
            {
                g.switchTimer = g.window.DispatcherQueue().CreateTimer();
                g.switchTimer.IsRepeating(false);
                g.switchTimer.Tick(Here([](auto&&, auto&&)
                    {
                        auto page = g_nextPage;
                        g_nextPage = nullptr;
                        Guarded(L"another page", [&] { ShowPage(page, true); });
                    }));
            }
            g.switchTimer.Stop();
            auto t0 = std::chrono::steady_clock::now();
            g_nextPage = MakePage(true);
            // What is left of the fade after making the page (at least a frame).
            auto spent = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0);
            g.switchTimer.Interval(std::max(std::chrono::milliseconds(16), std::chrono::milliseconds(95) - spent));
            g.switchTimer.Start();
        }


        // ------------------------------------------------------------ refreshing in place
        // The core sends the data again after every change (one made here, or on the desktop).
        // Building the window anew for that lost the scroll position, the focus and the clip,
        // and blinked: the page is updated where it is instead. Values the controls show are set
        // on them; only a page that changed its shape (a rule added, a box gone) gets new cards,
        // in the same scroller, so it stays where it was scrolled to.

        // A page's markup without what its controls show (switches, checks, picks, sliders,
        // typed text, open groups, named texts): equal for two pages whose controls can be set
        // from one to the other.
        std::wstring Shape(const std::wstring& x)
        {
            static const std::pair<const wchar_t*, const wchar_t*> kValues[] = {
                { L"<ToggleSwitch ", L" IsOn=\"" }, { L"<CheckBox ", L" IsChecked=\"" }, { L"<ComboBoxItem ", L" IsSelected=\"" },
                { L"<Expander ", L" IsExpanded=\"" }, { L"<Slider ", L" Value=\"" }, { L"<NumberBox ", L" Value=\"" }, { L"<TextBox ", L" Text=\"" }, { L"<TextBlock x:Name=", L" Text=\"" } };
            std::wstring o;
            o.reserve(x.size());
            size_t i = 0;
            while (i < x.size())
            {
                size_t lt = x.find(L'<', i);
                size_t gt = lt == std::wstring::npos ? lt : x.find(L'>', lt);
                if (gt == std::wstring::npos) { o.append(x, i, std::wstring::npos); break; }
                o.append(x, i, lt - i);
                std::wstring tag = x.substr(lt, gt - lt + 1);
                for (auto const& [el, attr] : kValues)
                    if (tag.compare(0, wcslen(el), el) == 0)
                        for (size_t p; (p = tag.find(attr)) != std::wstring::npos;)
                        {
                            size_t q = tag.find(L'"', p + wcslen(attr));
                            if (q == std::wstring::npos) break;
                            tag.erase(p, q + 1 - p);
                        }
                o += tag;
                i = gt + 1;
            }
            return o;
        }

        // The pick a combo box's markup makes (-1: none).
        int Picked(muxc::ComboBox const& c)
        {
            auto items = c.Items();
            for (uint32_t i = 0; i < items.Size(); i++)
                if (auto it = items.GetAt(i).try_as<muxc::ComboBoxItem>(); it && it.IsSelected()) return (int)i;
            return c.SelectedIndex();
        }

        // A value as XAML reads it from an attribute: XML's references (&amp;, &#10;...) and
        // its line breaks and tabs as spaces; a text's "{" (see kBrace) as itself.
        std::wstring AttrText(const std::wstring& s)
        {
            std::wstring o;
            o.reserve(s.size());
            for (size_t i = 0; i < s.size(); i++)
            {
                wchar_t c = s[i];
                if (c == L'\r' && i + 1 < s.size() && s[i + 1] == L'\n') continue;
                if (c == L'\r' || c == L'\n' || c == L'\t') { o += L' '; continue; }
                if (c == kBrace) { o += L'{'; continue; }
                size_t semi = c == L'&' ? s.find(L';', i) : std::wstring::npos;
                if (semi == std::wstring::npos) { o += c; continue; }
                std::wstring ref = s.substr(i + 1, semi - i - 1);
                if (ref == L"lt") o += L'<';
                else if (ref == L"gt") o += L'>';
                else if (ref == L"amp") o += L'&';
                else if (ref == L"quot") o += L'"';
                else if (ref == L"apos") o += L'\'';
                else if (ref.size() > 1 && ref[0] == L'#')
                {
                    bool hex = ref[1] == L'x' || ref[1] == L'X';
                    unsigned long v = wcstoul(ref.c_str() + (hex ? 2 : 1), nullptr, hex ? 16 : 10);
                    if (v > 0xFFFF) { v -= 0x10000; o += (wchar_t)(0xD800 + (v >> 10)); o += (wchar_t)(0xDC00 + (v & 0x3FF)); }
                    else o += (wchar_t)v;
                }
                else { o += c; continue; }
                i = semi;
            }
            return o;
        }

        // An element's tag in a page's markup: where it starts and ends, and what it is.
        struct TagRef { size_t lt = std::wstring::npos, gt = std::wstring::npos; std::wstring el; };
        TagRef TagAround(const std::wstring& x, size_t at)
        {
            TagRef t;
            size_t lt = x.rfind(L'<', at), gt = x.find(L'>', at);
            if (lt == std::wstring::npos || gt == std::wstring::npos) return t;
            size_t e = lt + 1;
            while (e < gt && !iswspace(x[e]) && x[e] != L'/' && x[e] != L'>') e++;
            t.lt = lt;
            t.gt = gt;
            t.el = x.substr(lt + 1, e - lt - 1);
            return t;
        }

        // An attribute's value in a tag (false: it has none).
        bool AttrOf(const std::wstring& x, TagRef const& t, const wchar_t* attr, std::wstring& out)
        {
            std::wstring k = std::wstring(L" ") + attr + L"=\"";
            // (Looked for in the tag alone, not the rest of the page.)
            size_t at = std::wstring_view(x).substr(t.lt, t.gt - t.lt).find(k);
            if (at == std::wstring_view::npos) return false;
            size_t p = t.lt + at + k.size();
            size_t q = x.find(L'"', p);
            if (q == std::wstring::npos || q > t.gt) return false;
            out = AttrText(x.substr(p, q - p));
            return true;
        }

        bool AttrOn(const std::wstring& x, TagRef const& t, const wchar_t* attr)
        {
            std::wstring v;
            return AttrOf(x, t, attr, v) && _wcsicmp(v.c_str(), L"True") == 0;
        }

        // The row a list's markup picks (-1: none).
        int PickedIn(const std::wstring& x, TagRef const& t)
        {
            if (t.gt == 0 || x[t.gt - 1] == L'/') return -1;
            size_t end = x.find(L"</ComboBox>", t.gt);
            int i = 0;
            for (size_t p = x.find(L"<ComboBoxItem", t.gt); p != std::wstring::npos && p < end; p = x.find(L"<ComboBoxItem", p + 1), i++)
            {
                TagRef it;
                it.lt = p;
                it.gt = x.find(L'>', p);
                if (AttrOn(x, it, L"IsSelected")) return i;
            }
            return -1;
        }

        // Set what `xaml` (the page's markup made from the new data) shows on the page that is
        // there, read from the markup itself: nothing is made for it. Text being typed, a slider
        // held and a list open are left alone.
        void SyncValues(mux::FrameworkElement const& shown, const std::wstring& xaml)
        {
            size_t changed = 0;
            // Moved cards: every named element of the page, found in one walk.
            std::map<std::wstring, mux::DependencyObject> named;
            if (g.moved)
            {
                std::function<void(mux::DependencyObject const&)> walk = [&](mux::DependencyObject const& o)
                {
                    if (auto fe = o.try_as<mux::FrameworkElement>(); fe && !fe.Name().empty() && !Gone(fe)) named.emplace(fe.Name().c_str(), o);
                    int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
                    for (int i = 0; i < n; i++) walk(mux::Media::VisualTreeHelper::GetChild(o, i));
                };
                walk(shown);
            }
            for (size_t p = 0; (p = xaml.find(L"x:Name=\"", p)) != std::wstring::npos;)
            {
                TagRef t = TagAround(xaml, p);
                p += 8;
                size_t q = xaml.find(L'"', p);
                if (q == std::wstring::npos) break;
                std::wstring name = xaml.substr(p, q - p);
                p = q;
                const std::wstring& el = t.el;
                if (el != L"ToggleSwitch" && el != L"CheckBox" && el != L"ComboBox" && el != L"Slider" && el != L"NumberBox" && el != L"TextBox" && el != L"Expander" && el != L"TextBlock") continue;
                mux::DependencyObject od{ nullptr };
                if (g.moved) { if (auto it = named.find(name); it != named.end()) od = it->second; }
                if (!od)
                {
                    auto o = shown.FindName(name);
                    if (Gone(o)) o = nullptr;
                    if (!o) o = FindLazy(name);
                    if (o) od = o.try_as<mux::DependencyObject>();
                }
                if (!od) continue;
                if (el == L"ToggleSwitch")
                {
                    bool v = AttrOn(xaml, t, L"IsOn");
                    if (auto b = od.try_as<muxc::ToggleSwitch>(); b && b.IsOn() != v) { b.IsOn(v); changed++; }
                }
                else if (el == L"CheckBox")
                {
                    bool v = AttrOn(xaml, t, L"IsChecked");
                    if (auto b = od.try_as<muxc::CheckBox>(); b && (b.IsChecked() && b.IsChecked().Value()) != v) { b.IsChecked(v); changed++; }
                }
                else if (el == L"ComboBox")
                {
                    int v = PickedIn(xaml, t);
                    if (auto b = od.try_as<muxc::ComboBox>(); b && v >= 0 && b.SelectedIndex() != v && !b.IsDropDownOpen()) { b.SelectedIndex(v); changed++; }
                }
                else if (el == L"Slider")
                {
                    std::wstring s;
                    double v = AttrOf(xaml, t, L"Value", s) ? _wtof(s.c_str()) : 0;
                    if (auto b = od.try_as<muxc::Slider>(); b && std::fabs(b.Value() - v) > 0.01 && b.FocusState() == mux::FocusState::Unfocused) { b.Value(v); changed++; }
                }
                else if (el == L"NumberBox")
                {
                    std::wstring s;
                    double v = AttrOf(xaml, t, L"Value", s) ? _wtof(s.c_str()) : std::numeric_limits<double>::quiet_NaN();
                    if (auto b = od.try_as<muxc::NumberBox>(); b && !(std::isnan(v) && std::isnan(b.Value())) && b.Value() != v && b.FocusState() == mux::FocusState::Unfocused) { b.Value(v); changed++; }
                }
                else if (el == L"TextBox")
                {
                    std::wstring v;
                    AttrOf(xaml, t, L"Text", v);
                    if (auto b = od.try_as<muxc::TextBox>(); b && b.Text() != v && b.FocusState() == mux::FocusState::Unfocused) { b.Text(winrt::hstring(v)); changed++; }
                }
                else if (el == L"Expander")
                {
                    bool v = AttrOn(xaml, t, L"IsExpanded");
                    if (auto b = od.try_as<muxc::Expander>(); b && b.IsExpanded() != v) { b.IsExpanded(v); changed++; }
                }
                else
                {
                    std::wstring v;
                    AttrOf(xaml, t, L"Text", v);
                    if (auto b = od.try_as<muxc::TextBlock>(); b && b.Text() != v) { b.Text(winrt::hstring(v)); changed++; }
                }
            }
            if (changed) Log(L"settings: %zu value(s) set in place", changed);
        }

        // (The way values were set before 2026-12-02: from the page made anew from the new data.
        // Kept for comparing in tests: DBX_SETTINGS_TIMING logs where the two disagree.)
        void SyncValuesParsed(mux::FrameworkElement const& shown, mux::FrameworkElement const& fresh, const std::wstring& xaml)
        {
            size_t changed = 0;
            // Moved cards: every named element of the page, found in one walk.
            std::map<std::wstring, mux::DependencyObject> named;
            if (g.moved)
            {
                std::function<void(mux::DependencyObject const&)> walk = [&](mux::DependencyObject const& o)
                {
                    if (auto fe = o.try_as<mux::FrameworkElement>(); fe && !fe.Name().empty()) named.emplace(fe.Name().c_str(), o);
                    int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
                    for (int i = 0; i < n; i++) walk(mux::Media::VisualTreeHelper::GetChild(o, i));
                };
                walk(shown);
            }
            for (size_t p = 0; (p = xaml.find(L"x:Name=\"", p)) != std::wstring::npos;)
            {
                p += 8;
                size_t q = xaml.find(L'"', p);
                if (q == std::wstring::npos) break;
                std::wstring name = xaml.substr(p, q - p);
                p = q;
                auto nw = fresh.FindName(name);
                mux::DependencyObject od{ nullptr };
                if (g.moved) { if (auto it = named.find(name); it != named.end()) od = it->second; }
                if (!od)
                {
                    auto o = shown.FindName(name);
                    if (!o) o = FindLazy(name);
                    if (o) od = o.try_as<mux::DependencyObject>();
                }
                if (!nw || !od) continue;
                if (auto n0 = nw.try_as<muxc::ToggleSwitch>())
                {
                    if (auto b = od.try_as<muxc::ToggleSwitch>(); b && b.IsOn() != n0.IsOn()) { b.IsOn(n0.IsOn()); changed++; }
                }
                else if (auto n1 = nw.try_as<muxc::CheckBox>())
                {
                    bool v = n1.IsChecked() && n1.IsChecked().Value();
                    if (auto b = od.try_as<muxc::CheckBox>(); b && (b.IsChecked() && b.IsChecked().Value()) != v) { b.IsChecked(v); changed++; }
                }
                else if (auto n2 = nw.try_as<muxc::ComboBox>())
                {
                    int v = Picked(n2);
                    if (auto b = od.try_as<muxc::ComboBox>(); b && v >= 0 && b.SelectedIndex() != v && !b.IsDropDownOpen()) { b.SelectedIndex(v); changed++; }
                }
                else if (auto n3 = nw.try_as<muxc::Slider>())
                {
                    if (auto b = od.try_as<muxc::Slider>(); b && std::fabs(b.Value() - n3.Value()) > 0.01 && b.FocusState() == mux::FocusState::Unfocused) { b.Value(n3.Value()); changed++; }
                }
                else if (auto n7 = nw.try_as<muxc::NumberBox>())
                {
                    if (auto b = od.try_as<muxc::NumberBox>(); b && b.Value() != n7.Value() && b.FocusState() == mux::FocusState::Unfocused) { b.Value(n7.Value()); changed++; }
                }
                else if (auto n4 = nw.try_as<muxc::TextBox>())
                {
                    if (auto b = od.try_as<muxc::TextBox>(); b && b.Text() != n4.Text() && b.FocusState() == mux::FocusState::Unfocused) { b.Text(n4.Text()); changed++; }
                }
                else if (auto n5 = nw.try_as<muxc::Expander>())
                {
                    if (auto b = od.try_as<muxc::Expander>(); b && b.IsExpanded() != n5.IsExpanded()) { b.IsExpanded(n5.IsExpanded()); changed++; }
                }
                else if (auto n6 = nw.try_as<muxc::TextBlock>())
                {
                    if (auto b = od.try_as<muxc::TextBlock>(); b && b.Text() != n6.Text()) { b.Text(n6.Text()); changed++; }
                }
            }
            if (changed) Log(L"settings timing: %zu value(s) the markup's reading missed", changed);
        }

        // A page's markup cut at its groups: what is outside them (each body a mark), and each
        // group's body by its name.
        std::pair<std::wstring, std::map<std::wstring, std::wstring>> SplitGroups(const std::wstring& x)
        {
            std::wstring out;
            std::map<std::wstring, std::wstring> bodies;
            const std::wstring open = L"<Expander x:Name=\"", head = L"</Expander.Header>", close = L"</Expander>";
            size_t i = 0;
            for (size_t at; (at = x.find(open, i)) != std::wstring::npos;)
            {
                size_t q = x.find(L'"', at + open.size());
                size_t from = q == std::wstring::npos ? q : x.find(head, q);
                size_t to = from == std::wstring::npos ? from : x.find(close, from);  // (no group holds another)
                if (to == std::wstring::npos) break;
                from += head.size();
                std::wstring name = x.substr(at + open.size(), q - at - open.size());
                out.append(x, i, from - i);
                out += L"{" + name + L"}";
                bodies[name] = x.substr(from, to - from);
                i = to;
            }
            out.append(x, i, std::wstring::npos);
            return { std::move(out), std::move(bodies) };
        }

        // The page changed only inside open groups: only
        // those groups' cards are made again, in the groups that are there. A page made anew
        // would replace every group, and an open one plays its opening again. False: the change
        // is not only that (make the page again).
        bool RefreshGroups(mux::FrameworkElement const& shown, const std::wstring& x)
        {
            auto [outNew, bodiesNew] = SplitGroups(x);
            auto [outOld, bodiesOld] = SplitGroups(g.shownXaml);
            if (Shape(outNew) != Shape(outOld) || bodiesNew.size() != bodiesOld.size()) return false;
            std::vector<muxc::Expander> remake;
            for (auto const& [name, body] : bodiesNew)
            {
                auto old = bodiesOld.find(name);
                if (old == bodiesOld.end()) return false;
                if (Shape(body) == Shape(old->second)) continue;
                long long id = 0;
                bool ours = swscanf_s(name.c_str(), L"W%lld", &id) == 1 || swscanf_s(name.c_str(), L"Box%lld", &id) == 1;
                // (Both open: a group opening or closing is FillGroup's.)
                if (!ours || body.rfind(L"<StackPanel>", 0) != 0 || old->second.rfind(L"<StackPanel>", 0) != 0) return false;
                auto ex = Find<muxc::Expander>(shown, name);
                auto now = ex ? ex.Content().try_as<mux::FrameworkElement>() : nullptr;
                if (!now) return false;
                remake.push_back(ex);
            }
            for (auto const& ex : remake)
            {
                auto now = ex.Content().try_as<mux::FrameworkElement>();
                std::erase_if(g.lazyRoots, [&](auto const& w) { auto r = w.get(); return !r || r == now; });
                now.Tag(winrt::box_value(L"stale"));
                FillGroup(ex);
                Log(L"settings: group %s changed, its cards made again", ex.Name().c_str());
            }
            // (Every other value, and what the groups' new cards show.)
            g.wiring = true;
            SyncValues(shown, x);
            return true;
        }

        // ------------------------------------------------------------ cards that come and go
        // A setting can bring others with it, take them away or lock them. Only those cards change
        // then, in the page that is there, opening and closing in place. (The page used to be made
        // anew for it: nothing could move, and every switch on it flashed.) The page's markup before
        // and after is read as a tree, and what differs is put on the elements made from it.
        struct Node
        {
            std::wstring tag, key;
            std::vector<std::pair<std::wstring, std::wstring>> attrs;
            std::vector<Node> kids;
            size_t from = 0, to = 0, head = 0;  // in the markup: all of it, and its start tag's end
            size_t shape = 0;                   // equal for two that show the same but for values

            const std::wstring* attr(std::wstring_view name) const
            {
                for (auto const& [k, v] : attrs)
                    if (k == name) return &v;
                return nullptr;
            }
            bool part() const { return tag.find(L'.') != std::wstring::npos; }  // (<Grid.RowDefinitions>)
        };

        // The element of `x` at `i` (a "<"); `i` goes past it. Throws where it is not markup.
        Node ReadNode(const std::wstring& x, size_t& i)
        {
            Node n;
            n.from = i;
            auto bad = [] { throw winrt::hresult_error(E_INVALIDARG, L"not markup"); };
            size_t p = i + 1, e = x.find_first_of(L" \t\r\n/>", p);
            if (e == std::wstring::npos) bad();
            n.tag = x.substr(p, e - p);
            for (p = e;;)
            {
                p = x.find_first_not_of(L" \t\r\n", p);
                if (p == std::wstring::npos) bad();
                if (x[p] == L'/' || x[p] == L'>') break;
                size_t eq = x.find(L"=\"", p), q = eq == std::wstring::npos ? eq : x.find(L'"', eq + 2);
                if (q == std::wstring::npos) bad();
                n.attrs.emplace_back(x.substr(p, eq - p), x.substr(eq + 2, q - eq - 2));
                p = q + 1;
            }
            const bool empty = x[p] == L'/';
            n.head = p + (empty ? 2 : 1);
            n.shape = std::hash<std::wstring>{}(Shape(x.substr(n.from, p - n.from) + L">"));
            i = n.head;
            while (!empty)
            {
                i = x.find(L'<', i);
                if (i == std::wstring::npos) bad();
                if (x[i + 1] == L'/') { i = x.find(L'>', i) + 1; break; }
                n.kids.push_back(ReadNode(x, i));
                n.shape = n.shape * 1000003 ^ n.kids.back().shape;
            }
            n.to = i;
            // What tells it from its neighbors: its name, else the first text in it (a card's title),
            // else the first name.
            std::function<const std::wstring*(Node const&, const wchar_t*)> first = [&](Node const& o, const wchar_t* k) -> const std::wstring*
            {
                if (auto v = o.attr(k); v && !v->empty()) return v;
                for (auto const& c : o.kids)
                    if (auto v = first(c, k)) return v;
                return nullptr;
            };
            auto own = n.attr(L"x:Name");
            auto text = own ? nullptr : first(n, L"Text");
            auto name = own || text ? nullptr : first(n, L"x:Name");
            n.key = n.tag + (own ? L"#" + *own : text ? L"\"" + *text : name ? L"#" + *name : std::wstring());
            return n;
        }

        const Node* NodeNamed(Node const& n, std::wstring_view name)
        {
            if (auto v = n.attr(L"x:Name"); v && *v == name) return &n;
            for (auto const& k : n.kids)
                if (auto r = NodeNamed(k, name)) return r;
            return nullptr;
        }

        // Cards coming in open from nothing, those going close; what is under them moves along.
        constexpr double kCardIn = 220, kCardOut = 170;

        void EndCards(bool keep)
        {
            if (g.cardsFrame) mux::Media::CompositionTarget::Rendering(std::exchange(g.cardsFrame, {}));
            if (g.cardsTimer) g.cardsTimer.Stop();
            for (auto& m : std::exchange(g.cardMoves, {}))
            {
                if (!keep) continue;
                if (m.in)
                {
                    const mux::DependencyProperty of[] = { mux::FrameworkElement::HeightProperty(), mux::FrameworkElement::MinHeightProperty(), mux::FrameworkElement::MarginProperty(), mux::UIElement::OpacityProperty() };
                    for (int i = 0; i < 4; i++)
                        if (m.was[i] == mux::DependencyProperty::UnsetValue()) m.card.ClearValue(of[i]);
                        else m.card.SetValue(of[i], m.was[i]);
                }
                else if (uint32_t at = 0; m.from && m.from.Children().IndexOf(m.card, at))
                    Replace(m.card, [&] { m.from.Children().RemoveAt(at); });
            }
        }

        void CardsStep()
        {
            const double ms = NowMs() - g.cardsSince;
            bool on = false;
            for (auto& m : g.cardMoves)
            {
                const double t = std::clamp(ms / (m.in ? kCardIn : kCardOut), 0.0, 1.0), eased = 1 - std::pow(1 - t, 3);
                const double k = m.in ? eased : 1 - eased;
                on |= t < 1;
                m.card.Opacity(m.in ? std::clamp((t - 0.15) / 0.6, 0.0, 1.0) : std::clamp(1 - t * 1.8, 0.0, 1.0));
                if (!m.tall) continue;
                m.card.MinHeight(0);
                m.card.Height(m.height * k);
                // (The space the stack puts beside it opens and closes too.)
                m.card.Margin(mux::ThicknessHelper::FromLengths(m.margin.Left, m.margin.Top * k, m.margin.Right, m.margin.Bottom * k - m.gap * (1 - k)));
            }
            if (!on) EndCards();
        }

        struct Patch
        {
            const std::wstring& was;
            const std::wstring& now;
            std::vector<mux::FrameworkElement> added;
            std::vector<State::CardMove> moves;
            int changed = 0;
        };

        mux::FrameworkElement MakeNode(Patch& c, Node const& n, bool wired = true)
        {
            std::wstring x = wired ? c.now.substr(n.from, n.to - n.from) : c.now.substr(n.from, n.head - n.from) + L"</" + n.tag + L">";
            // (The live samples are held on to by what paints them: such a page is made anew.)
            if (x.find(L"Sample") != std::wstring::npos) throw winrt::hresult_error(E_NOTIMPL, L"a sample");
            if (!n.attr(L"xmlns"))
                x.insert(1 + n.tag.size(), L" xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" xmlns:x=\"http://schemas.microsoft.com/winfx/2006/xaml\"");
            auto e = LoadXaml(x);
            if (wired) c.added.push_back(e);
            c.changed++;
            return e;
        }

        // `n` leaves the page: its names are not found any more, its lists close.
        void Forget(Patch& c, Node const& n, mux::UIElement const& live)
        {
            c.changed++;
            std::erase_if(g.gone, [](auto const& w) { return !w.get(); });
            std::function<void(Node const&)> each = [&](Node const& o)
            {
                if (auto name = o.attr(L"x:Name"))
                {
                    winrt::Windows::Foundation::IInspectable e = nullptr;
                    if (auto body = ShownBody()) e = Find<mux::FrameworkElement>(body, *name);
                    if (auto fe = e.try_as<mux::FrameworkElement>()) g.gone.push_back(winrt::make_weak(fe));
                    g_sliders.erase(*name);
                    std::erase_if(g_colors, [&](ColorCtl const& k) { return k.name == *name; });
                }
                for (auto const& k : o.kids) each(k);
            };
            each(n);
            std::erase_if(g.lazyRoots, [&](auto const& w) { auto r = w.get(); return !r || r == live; });
            EachControl(live, [](muxc::Control const& k)
                {
                    if (auto cb = k.try_as<muxc::ComboBox>(); cb && cb.IsDropDownOpen()) cb.IsDropDownOpen(false);
                    return true;
                });
        }

        // The start tag's differences, put on the element. False: one of them cannot be.
        bool PatchAttrs(mux::UIElement const& live, Node const& o, Node const& n)
        {
            auto differs = [&](std::pair<std::wstring, std::wstring> const& a, Node const& in) { auto v = in.attr(a.first); return !v || *v != a.second; };
            std::set<std::wstring> names;
            for (auto const& a : o.attrs) if (differs(a, n)) names.insert(a.first);
            for (auto const& a : n.attrs) if (differs(a, o)) names.insert(a.first);
            for (auto const& k : names)
            {
                auto v = n.attr(k);
                std::wstring to = v ? AttrText(*v) : L"";
                auto fe = live.try_as<mux::FrameworkElement>();
                auto text = live.try_as<muxc::TextBlock>();
                if (k == L"AutomationProperties.HelpText") mux::Automation::AutomationProperties::SetHelpText(live, to);
                else if (k == L"AutomationProperties.Name") mux::Automation::AutomationProperties::SetName(live, to);
                else if (k == L"ToolTipService.ToolTip") muxc::ToolTipService::SetToolTip(live, v ? winrt::box_value(winrt::hstring(to)) : nullptr);
                else if (k == L"Opacity") live.Opacity(v ? _wtof(to.c_str()) : 1.0);
                else if (k == L"IsEnabled" && live.try_as<muxc::Control>()) live.as<muxc::Control>().IsEnabled(to != L"False");
                else if (k == L"MinHeight" && fe) { if (v) fe.MinHeight(_wtof(to.c_str())); else fe.ClearValue(mux::FrameworkElement::MinHeightProperty()); }
                else if (k == L"Text" && text) text.Text(to);
                // (As far as another setting leaves room: the same slider goes on, with its focus.)
                else if (k == L"Maximum" && v && live.try_as<muxc::Slider>()) live.as<muxc::Slider>().Maximum(_wtof(to.c_str()));
                // (A group's first row has no line over it: another row is first now.)
                else if (k == L"BorderThickness" && live.try_as<muxc::Border>() && (!v || to == L"0"))
                {
                    if (v) live.as<muxc::Border>().BorderThickness({});
                    else live.ClearValue(muxc::Border::BorderThicknessProperty());
                }
                // (No longer gray. The other way it is made again: a theme's brush is markup's to find.)
                else if (k == L"Foreground" && !v && text) text.ClearValue(muxc::TextBlock::ForegroundProperty());
                else if (k == L"Foreground" && !v && live.try_as<muxc::FontIcon>()) live.ClearValue(muxc::IconElement::ForegroundProperty());
                // (What a control shows: SyncValues.)
                else if (k == L"IsOn" || k == L"IsChecked" || k == L"IsSelected" || k == L"IsExpanded" || k == L"Value") continue;
                else return false;
            }
            return true;
        }

        // The live element made from `o`, as `n` has it. False: it is to be made again.
        bool PatchNode(Patch& c, mux::UIElement const& live, Node const& o, Node const& n);

        // In place of `was` (from `o`) what `n` says: `was` itself where it only gets, or loses, the
        // holder that locks it (its switch stays the one it is); else a new one.
        mux::UIElement Another(Patch& c, mux::UIElement const& was, Node const& o, Node const& n, std::function<void()> const& take)
        {
            auto same = [&](mux::UIElement const& e, Node const& a, Node const& b) -> mux::UIElement
            {
                if (a.tag == b.tag && PatchNode(c, e, a, b)) return e;
                Forget(c, a, e);
                return MakeNode(c, b);
            };
            if (n.tag == L"ContentControl" && o.tag != n.tag && n.kids.size() == 1 && n.kids[0].tag == o.tag)
            {
                auto holder = MakeNode(c, n, false).as<muxc::ContentControl>();
                take();
                holder.Content(same(was, o, n.kids[0]));
                return holder;
            }
            if (auto holder = was.try_as<muxc::ContentControl>(); holder && o.tag == L"ContentControl" && o.tag != n.tag && o.kids.size() == 1 && o.kids[0].tag == n.tag)
                if (auto held = holder.Content().try_as<mux::UIElement>())
                {
                    holder.Content(nullptr);
                    take();
                    c.changed++;
                    return same(held, o.kids[0], n);
                }
            Forget(c, o, was);
            auto made = MakeNode(c, n);
            Replace(was, take);
            return made;
        }

        // Which of `a` stay as which of `b`, in order: the most that are equal by `same`.
        std::vector<std::pair<int, int>> Align(size_t n, size_t m, std::function<bool(size_t, size_t)> const& same)
        {
            std::vector<std::vector<int>> best(n + 1, std::vector<int>(m + 1));
            for (size_t i = n; i-- > 0;)
                for (size_t j = m; j-- > 0;)
                    best[i][j] = same(i, j) ? best[i + 1][j + 1] + 1 : std::max(best[i + 1][j], best[i][j + 1]);
            std::vector<std::pair<int, int>> v;
            for (size_t i = 0, j = 0; i < n && j < m;)
                if (same(i, j)) v.emplace_back((int)i++, (int)j++);
                else if (best[i + 1][j] >= best[i][j + 1]) i++;
                else j++;
            return v;
        }

        bool PatchKids(Patch& c, muxc::Panel const& panel, std::vector<Node const*> const& o, std::vector<Node const*> const& n)
        {
            auto live = panel.Children();
            if (live.Size() != o.size()) return false;  // (something put more in it: not ours to match)
            auto stack = panel.try_as<muxc::StackPanel>();
            const bool tall = stack && stack.Orientation() == muxc::Orientation::Vertical;
            // Pairs: the same; between those, the same thing changed; and what is left one for one.
            std::vector<std::pair<int, int>> pairs = Align(o.size(), n.size(), [&](size_t i, size_t j) { return o[i]->shape == n[j]->shape; });
            pairs.emplace_back((int)o.size(), (int)n.size());
            std::vector<std::pair<int, int>> all;
            int i0 = 0, j0 = 0;
            for (auto [i1, j1] : pairs)
            {
                auto near_ = Align(i1 - i0, j1 - j0, [&](size_t i, size_t j) { return o[i0 + i]->key == n[j0 + j]->key; });
                if (near_.empty() && i1 - i0 == j1 - j0)
                    for (int k = 0; k < i1 - i0; k++)
                        if (o[i0 + k]->tag == n[j0 + k]->tag || o[i0 + k]->tag == L"ContentControl" || n[j0 + k]->tag == L"ContentControl") near_.emplace_back(k, k);
                for (auto [i, j] : near_) all.emplace_back(i0 + i, j0 + j);
                if (i1 < (int)o.size() || j1 < (int)n.size()) all.emplace_back(i1, j1);
                i0 = i1 + 1;
                j0 = j1 + 1;
            }
            all.emplace_back((int)o.size(), (int)n.size());
            uint32_t at = 0;
            int i = 0, j = 0;
            const double gap = tall ? stack.Spacing() : 0;
            for (auto [pi, pj] : all)
            {
                for (; i < pi; i++)
                {
                    auto e = live.GetAt(at).as<mux::FrameworkElement>();
                    Forget(c, *o[i], e);
                    // (Out of a grid at once: another card may be where it was.)
                    if (!tall) { Replace(e, [&] { live.RemoveAt(at); }); continue; }
                    State::CardMove m;
                    m.card = e; m.from = panel; m.tall = true; m.height = e.ActualHeight(); m.gap = gap; m.margin = e.Margin();
                    e.IsHitTestVisible(false);
                    c.moves.push_back(std::move(m));
                    at++;
                }
                for (; j < pj; j++)
                {
                    auto e = MakeNode(c, *n[j]);
                    live.InsertAt(at++, e);
                    State::CardMove m;
                    m.card = e; m.in = true; m.tall = tall; m.gap = gap; m.margin = e.Margin();
                    c.moves.push_back(std::move(m));
                }
                if (pi == (int)o.size() || pj == (int)n.size()) break;
                auto e = live.GetAt(at);
                if (!(o[pi]->tag == n[pj]->tag && PatchNode(c, e, *o[pi], *n[pj])))
                {
                    auto made = Another(c, e, *o[pi], *n[pj], [&] { live.RemoveAt(at); });
                    live.InsertAt(at, made);
                }
                at++;
                i = pi + 1;
                j = pj + 1;
            }
            return true;
        }

        bool PatchNode(Patch& c, mux::UIElement const& live, Node const& o, Node const& n)
        {
            if (o.shape == n.shape) return true;
            if (o.tag != n.tag || !PatchAttrs(live, o, n)) return false;
            // Its parts (columns, brushes): only a group's header may differ.
            auto split = [](Node const& x, bool parts) { std::vector<Node const*> v; for (auto const& k : x.kids) if (k.part() == parts) v.push_back(&k); return v; };
            auto op = split(o, true), np = split(n, true), ok = split(o, false), nk = split(n, false);
            auto ex = live.try_as<muxc::Expander>();
            if (op.size() != np.size()) return false;
            for (size_t i = 0; i < op.size(); i++)
            {
                if (op[i]->shape == np[i]->shape) continue;
                if (!ex || op[i]->tag != L"Expander.Header" || np[i]->tag != op[i]->tag || op[i]->kids.size() != 1 || np[i]->kids.size() != 1) return false;
                auto header = ex.Header().try_as<mux::UIElement>();
                if (!header || !PatchNode(c, header, op[i]->kids[0], np[i]->kids[0])) return false;
            }
            if (o.tag == L"StackPanel" || o.tag == L"Grid")
            {
                auto panel = live.try_as<muxc::Panel>();
                return panel && PatchKids(c, panel, ok, nk);
            }
            bool same = ok.size() == nk.size();
            for (size_t i = 0; same && i < ok.size(); i++) same = ok[i]->shape == nk[i]->shape;
            if (same) return true;
            if (ok.size() != 1 || nk.size() != 1) return false;
            // One thing in it.
            auto border = live.try_as<muxc::Border>();
            auto holder = ex || border ? nullptr : live.try_as<muxc::ContentControl>();
            if (!border && !ex && !(holder && o.tag == L"ContentControl")) return false;
            if (ex)
            {
                // (Opening and closing are FillGroup's.)
                auto lazy = [](Node const& b) { auto v = b.attr(L"x:Name"); return v && v->size() > 4 && v->compare(v->size() - 4, 4, L"Lazy") == 0; };
                if (lazy(*ok[0]) || lazy(*nk[0])) return false;
            }
            auto inner = border ? border.Child() : (ex ? ex.Content() : holder.Content()).try_as<mux::UIElement>();
            if (!inner) return false;
            if (ok[0]->tag == nk[0]->tag && PatchNode(c, inner, *ok[0], *nk[0])) return true;
            auto put = [&](mux::UIElement const& e) { if (border) border.Child(e); else if (ex) ex.Content(e); else holder.Content(e); };
            put(Another(c, inner, *ok[0], *nk[0], [&] { put(nullptr); }));
            return true;
        }

        // A new card's controls do what they are for, and the other cards' go on as they were: the
        // lists of what the page paints (sliders, colors, samples) keep theirs.
        void WirePart(mux::FrameworkElement const& e)
        {
            auto lazy = std::exchange(g.lazyRoots, {});
            bool moved = std::exchange(g.moved, false);
            auto sliders = std::exchange(g_sliders, {});
            auto colors = std::exchange(g_colors, {});
            auto presets = std::exchange(g_presets, {});
            auto sel = g_sel;
            auto menu = std::move(g_menuPreview);
            auto look = g.lookRoot;
            bool ok = Guarded(L"a card's controls", [&] { Wire(e); });
            g.lazyRoots = std::move(lazy);
            g.lazyRoots.push_back(winrt::make_weak(e));
            g.moved = moved;
            for (auto& kv : sliders) g_sliders.emplace(kv.first, kv.second);
            for (auto& k : colors)
                if (std::none_of(g_colors.begin(), g_colors.end(), [&](ColorCtl const& x) { return x.name == k.name; })) g_colors.push_back(k);
            for (auto& k : presets)
                if (std::none_of(g_presets.begin(), g_presets.end(), [&](auto const& x) { return x.first == k.first; })) g_presets.push_back(k);
            g_sel = sel;
            g_menuPreview = std::move(menu);
            g.lookRoot = look;
            if (!ok) throw winrt::hresult_error(E_FAIL, L"not wired");
        }

        // The shown page as `x` has it, changed where it differs. False: make the page again.
        bool PatchPage(mux::FrameworkElement const& shown, const std::wstring& x)
        {
            // (Home's map and tiles are filled in apart from its markup.)
            if (g.page == L"home" || g.page == L"welcome") return false;
            const double t0 = NowMs();
            size_t a = 0, b = 0;
            const Node was = ReadNode(g.shownXaml, a), now = ReadNode(x, b);
            auto ob = NodeNamed(was, L"PageBody"), nb = NodeNamed(now, L"PageBody");
            auto body = Find<muxc::StackPanel>(shown, L"PageBody");
            if (!ob || !nb || !body) return false;
            // (Around the cards only the title may differ.)
            if (Shape(g.shownXaml.substr(0, ob->from)) != Shape(x.substr(0, nb->from)) || Shape(g.shownXaml.substr(ob->to)) != Shape(x.substr(nb->to))) return false;
            EndCards();
            Patch c{ g.shownXaml, x };
            g.wiring = true;
            if (!PatchNode(c, body, *ob, *nb)) return false;
            for (auto const& e : c.added) WirePart(e);
            SyncValues(shown, x);
            if (double w = body.ActualWidth(); w > 0 && w < kReflowFrom)
                for (auto const& k : body.Children()) Reflow(k, w);
            Log(L"settings: page %s changed in place: %d part(s), %zu coming or going, in %.1f ms", g.page.c_str(), c.changed, c.moves.size(), NowMs() - t0);
            if (c.moves.empty()) return true;
            // As tall as they are to be, before the first frame shows them.
            body.UpdateLayout();
            for (auto& m : c.moves)
            {
                if (!m.in) continue;
                m.height = m.card.ActualHeight();
                const mux::DependencyProperty of[] = { mux::FrameworkElement::HeightProperty(), mux::FrameworkElement::MinHeightProperty(), mux::FrameworkElement::MarginProperty(), mux::UIElement::OpacityProperty() };
                for (int i = 0; i < 4; i++) m.was[i] = m.card.ReadLocalValue(of[i]);
            }
            g.cardMoves = std::move(c.moves);
            if (!Animates()) { EndCards(); return true; }
            g.cardsSince = NowMs();
            CardsStep();
            g.cardsFrame = mux::Media::CompositionTarget::Rendering(Here([](auto&&, auto&&) { Guarded(L"cards moving", [] { CardsStep(); }); }));
            // (A window nobody sees gets no frames: there all the same, in a moment.)
            if (!g.cardsTimer)
            {
                g.cardsTimer = g.window.DispatcherQueue().CreateTimer();
                g.cardsTimer.IsRepeating(false);
                g.cardsTimer.Interval(std::chrono::milliseconds(600));
                g.cardsTimer.Tick(Here([](auto&&, auto&&) { Guarded(L"cards in place", [] { EndCards(); }); }));
            }
            g.cardsTimer.Stop();
            g.cardsTimer.Start();
            return true;
        }

        // Show the new data on the page that is there. False: it cannot be (build the window).
        bool Refresh()
        {
            // The form owns its draft until Apply or Close, even if Settings refreshes.
            if (g.page == L"welcome") { PaintPresets(); return true; }
            auto cur = CurrentPage();
            double t0 = NowMs();
            std::wstring x = PageXaml(cur, false);
            if (Timing()) Log(L"settings timing: refresh of %s: markup made in %.1f ms%s", g.page.c_str(), NowMs() - t0, x == g.shownXaml ? L", the same" : L"");
            auto root = g.window.Content().try_as<mux::FrameworkElement>();
            auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr };
            auto shown = nav ? nav.Content().try_as<mux::FrameworkElement>() : mux::FrameworkElement{ nullptr };
            if (shown) PaintAppearanceSample(shown);
            if (x == g.shownXaml)
            {
                // (Home's map is not in the page's markup: it may have changed alone.)
                if (g.page == L"home" && shown) PutMap(shown);
                if (g.page == L"look") PaintPresets();
                return true;
            }
            auto sv = shown ? Find<muxc::ScrollViewer>(shown, L"Scroll") : muxc::ScrollViewer{ nullptr };
            if (!sv) return false;
            mux::FrameworkElement fresh{ nullptr };
            bool same = Shape(x) == Shape(g.shownXaml);
            if (same)
            {
                // Only values changed: they are read from the markup, nothing is made.
                double t1 = NowMs();
                g.wiring = true;
                SyncValues(shown, x);
                if (g.page == L"home") PutMap(shown);
                if (Timing())
                {
                    Log(L"settings timing: refresh of %s: values set in %.1f ms", g.page.c_str(), NowMs() - t1);
                    // (Tests: what the page made anew would have set besides.)
                    if (Guarded(L"page XAML", [&] { fresh = LoadXaml(x); })) SyncValuesParsed(shown, fresh, x);
                }
            }
            else if (bool patched = false; Guarded(L"cards in place", [&] { patched = PatchPage(shown, x); }) && patched)
            {
            }
            else if (bool inPlace = false; EndCards(), Guarded(L"group XAML", [&] { inPlace = RefreshGroups(shown, x); }) && inPlace)
            {
                if (g.page == L"home") PutMap(shown);
            }
            else
            {
                double t1 = NowMs();
                if (!Guarded(L"page XAML", [&] { fresh = LoadXaml(x); })) return false;
                if (Timing()) Log(L"settings timing: refresh of %s: read in %.1f ms", g.page.c_str(), NowMs() - t1);
                g.wiring = true;
                ++g.fillGen;
                g.fillPending = 0;
                if (g.fillTimer) { g.fillTimer.Stop(); g.fillTimer = nullptr; }
                g.lazyRoots.clear();
                // New cards in the same scroller (it keeps its position; the content is moved
                // out of the page it was made in, after its controls were wired there).
                auto fsv = Find<muxc::ScrollViewer>(fresh, L"Scroll");
                auto content = fsv ? fsv.Content() : nullptr;
                if (!content) { g.wiring = false; return false; }
                g.gone.clear();
                g.moved = false;  // (its names are its own: no walk for the ones a page lacks)
                // Changing a palette or a dependent option may replace the page.
                muxc::Control focus{ nullptr };
                if ((cur->group && std::wstring_view(cur->group) == L"look") || g.page == L"widgetsettings" || g.page == L"search" || g.page == L"sidebar")
                    if (auto old = mux::Input::FocusManager::GetFocusedElement(shown.XamlRoot()).try_as<muxc::Control>();
                        old && !old.Name().empty() && Find<muxc::Control>(shown, old.Name().c_str()) == old)
                        focus = Find<muxc::Control>(fresh, old.Name().c_str());
                Wire(fresh);
                if (g.page == L"look") g.lookRoot = winrt::make_weak(shown);
                fsv.Content(nullptr);
                Replace(sv.Content(), [&] { sv.Content(content); });
                g.movedNames = fresh;
                g.moved = true;
                if (focus) focus.Focus(mux::FocusState::Programmatic);
                Log(L"settings: page %s changed, its cards made again", g.page.c_str());
            }
            PaintStyle(shown);
            PaintSel();
            PaintMenu();
            PaintNums();
            PaintColors();
            PaintPresets();
            g.shownXaml = x;
            // (A group's cards still coming in end the wiring themselves: see FillGroup.)
            g.window.DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, Here([] { if (!g.fillPending) g.wiring = false; }));
            return true;
        }

        // ------------------------------------------------------------ the window's own look
        // Appearance > Settings window (PowerToys' "App theme", and more): light or dark,
        // Mica, Mica Alt or acrylic behind it, and an accent of its own, put under every key
        // WinUI's controls take their accent from (AccentKeys.h, made from its generic.xaml).
        // Windows' own unless changed. Applied to a new root (Build), and a change where it is
        // (RestyleInPlace).
        PerWindow<std::wstring> g_lookSig_, g_backdrop_;
#define g_lookSig g_lookSig_()
#define g_backdrop g_backdrop_()

        std::wstring WindowLookSig() { return g.data.GetNamedObject(L"window", JsonObject()).Stringify().c_str(); }

        bool SystemDark()
        {
            DWORD v = 1, n = sizeof(v);
            RegGetValueW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", L"AppsUseLightTheme", RRF_RT_REG_DWORD, nullptr, &v, &n);
            return v == 0;
        }

        winrt::Windows::UI::Color MixColor(winrt::Windows::UI::Color a, winrt::Windows::UI::Color b, double t)
        {
            auto m = [t](uint8_t x, uint8_t y) { return (uint8_t)std::lround(x + (y - x) * t); };
            return { 255, m(a.R, b.R), m(a.G, b.G), m(a.B, b.B) };
        }

        double RelativeLuminance(winrt::Windows::UI::Color c)
        {
            auto linear = [](uint8_t v)
            {
                double s = v / 255.0;
                return s <= 0.04045 ? s / 12.92 : std::pow((s + 0.055) / 1.055, 2.4);
            };
            return 0.2126 * linear(c.R) + 0.7152 * linear(c.G) + 0.0722 * linear(c.B);
        }

        // WinUI's translucent gray brushes assume pure black or white ink. On a
        // lower-contrast palette keep the hue, strengthening only faint lettering.
        winrt::Windows::UI::Color ReadableText(winrt::Windows::UI::Color fg, winrt::Windows::UI::Color bg, double minimum)
        {
            double l = RelativeLuminance(bg) + 0.05;
            auto fits = [&](auto c)
            {
                double v = RelativeLuminance(c) + 0.05;
                return std::max(l, v) >= minimum * std::min(l, v);
            };
            auto visible = MixColor(bg, fg, fg.A / 255.0);
            if (fits(visible)) return fg;
            uint8_t v = l > 0.229 ? 0 : 255;
            winrt::Windows::UI::Color end{ 255, v, v, v };
            for (int i = 1; i < 8; ++i)
            {
                auto c = MixColor(visible, end, i / 8.0);
                if (fits(c)) return c;
            }
            return end;
        }

        // The Undo bar's colors: the window's own (its palette, or Windows' theme and accent), but
        // well apart from the page it lies over: its background taken toward the accent and the
        // text, further until it stands out, with an edge of the accent.
        void PaintUndoBar(mux::FrameworkElement const& root)
        {
            using C = winrt::Windows::UI::Color;
            auto w = g.data.GetNamedObject(L"window", JsonObject());
            bool dark = root.ActualTheme() == mux::ElementTheme::Dark;
            C bg = dark ? C{ 255, 0x20, 0x20, 0x20 } : C{ 255, 0xF3, 0xF3, 0xF3 }, ink = dark ? C{ 255, 255, 255, 255 } : C{ 255, 0x1A, 0x1A, 0x1A };
            std::wstring accent = w.GetNamedString(L"accent", L"").c_str();
            if (auto v = w.GetNamedValue(L"colors", JsonValue::CreateNullValue()); v.ValueType() == JsonValueType::Object)
            {
                auto pal = v.GetObject();
                auto role = [&](const wchar_t* k, C& c) { if (std::wstring h = pal.GetNamedString(k, L"").c_str(); IsHex(h)) c = ArgbColor(h); };
                role(L"bg", bg);
                role(L"text", ink);
                if (std::wstring a = pal.GetNamedString(L"accent", L"").c_str(); IsHex(a)) accent = a;
            }
            C tint = ArgbColor(IsHex(accent) ? accent : L"#" + AccentRgb());
            HIGHCONTRAST hc{ sizeof(hc) };
            SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof(hc), &hc, 0);
            bool contrast = hc.dwFlags & HCF_HIGHCONTRASTON;
            C card = bg;
            if (contrast)
            {
                auto sys = [](int i) { COLORREF c = GetSysColor(i); return C{ 255, GetRValue(c), GetGValue(c), GetBValue(c) }; };
                card = sys(COLOR_WINDOW); ink = sys(COLOR_WINDOWTEXT); tint = sys(COLOR_HIGHLIGHT);
            }
            else
            {
                auto apart = [&](C c)
                {
                    double a = RelativeLuminance(c) + 0.05, b = RelativeLuminance(bg) + 0.05;
                    return std::max(a, b) / std::min(a, b);
                };
                for (int i = 0; i < 12; i++)
                {
                    card = MixColor(MixColor(bg, tint, 0.24 + i * 0.03), ink, (dark ? 0.08 : 0.02) + i * 0.02);
                    if (apart(card) >= (dark ? 1.9 : 1.35)) break;
                }
            }
            auto brush = [](C c) { return mux::Media::SolidColorBrush(c); };
            C text = ReadableText(ink, card, 4.5), soft = text, faint = text;
            soft.A = 0xD0;
            faint.A = 0x1C;
            Find<muxc::Grid>(root, L"UndoBar").Background(brush(card));
            Find<muxc::Border>(root, L"UndoBarEdge").BorderBrush(brush(contrast ? ink : MixColor(card, tint, 0.65)));
            Find<muxc::TextBlock>(root, L"UndoBarText").Foreground(brush(text));
            Find<muxc::FontIcon>(root, L"UndoBarIcon").Foreground(brush(soft));
            Find<muxc::Border>(root, L"UndoBarTrack").Background(brush(faint));
            Find<muxc::Border>(root, L"UndoBarLine").Background(brush(ReadableText(tint, card, 2.0)));
        }

        // The window's outline (Appearance › Settings window): Windows draws its 1 px edge in the
        // color; a wider one is the page's own border inside it, with the window's corners (none
        // while maximized).
        void FitOutlineCorners(mux::FrameworkElement const& root)
        {
            if (auto grid = root.try_as<mux::Controls::Grid>())
                if (grid.BorderThickness().Left > 0) grid.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(IsZoomed(g.hwnd) ? 0 : 8));
        }

        void ApplyOutline(mux::FrameworkElement const& root, bool contrast)
        {
            auto w = g.data.GetNamedObject(L"window", JsonObject());
            double width = contrast ? 0 : w.GetNamedNumber(L"outline", 0);
            std::wstring rgb = w.GetNamedString(L"outlineRgb", L"").c_str();
            if (!IsHex(rgb)) rgb = L"#" + AccentRgb();
            auto c = ArgbColor(rgb);
            COLORREF edge = width > 0 ? RGB(c.R, c.G, c.B) : 0xFFFFFFFF;  // (DWMWA_COLOR_DEFAULT)
            DwmSetWindowAttribute(g.hwnd, 34 /* DWMWA_BORDER_COLOR */, &edge, sizeof(edge));
            auto grid = root.try_as<mux::Controls::Grid>();
            if (!grid) return;
            if (width > 1)
            {
                grid.BorderBrush(mux::Media::SolidColorBrush(c));
                grid.BorderThickness(mux::ThicknessHelper::FromUniformLength(width));
                FitOutlineCorners(root);
            }
            else
            {
                grid.BorderThickness(mux::ThicknessHelper::FromUniformLength(0));
                grid.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(0));
            }
        }

        // The brushes a look puts over WinUI's (its grays, its accent), one per key and kept: a look
        // changed while the page stays changes their colors where they are (RestyleInPlace), as
        // what shows took them when it was made. (A key put in or taken out then is not read again.)
        PerWindow<std::map<std::wstring, mux::Media::SolidColorBrush>> g_lookBrushes_;
#define g_lookBrushes g_lookBrushes_()
        PerWindow<winrt::weak_ref<mux::FrameworkElement>> g_lookRoot_;
#define g_lookRoot g_lookRoot_()
        PerWindow<std::set<std::wstring>> g_lookKeys_;   // the keys in that root's resources
#define g_lookKeys g_lookKeys_()

        // A custom palette, Mica Alt or Acrylic. Uncustomized Base Mica uses WinUI directly.
        struct WindowBackdrop : mux::Media::SystemBackdropT<WindowBackdrop>
        {
            using Target = winrt::Microsoft::UI::Composition::ICompositionSupportsSystemBackdrop;
            using Color = winrt::Windows::UI::Color;
            winrt::Microsoft::UI::Composition::SystemBackdrops::MicaController mica{ nullptr };
            winrt::Microsoft::UI::Composition::SystemBackdrops::DesktopAcrylicController acrylic{ nullptr };
            winrt::Microsoft::UI::Composition::SystemBackdrops::SystemBackdropConfiguration config;
            std::wstring kind;
            std::optional<Color> color;

            WindowBackdrop(std::wstring const& k, std::optional<Color> c) : kind(k), color(c)
            {
                // (Not a flat color as soon as another window is in front, either.)
                config.IsInputActive(true);
                if (kind == L"acrylic") acrylic = winrt::Microsoft::UI::Composition::SystemBackdrops::DesktopAcrylicController();
                else
                {
                    mica = winrt::Microsoft::UI::Composition::SystemBackdrops::MicaController();
                    if (kind == L"micaAlt") mica.Kind(winrt::Microsoft::UI::Composition::SystemBackdrops::MicaKind::BaseAlt);
                }
            }

            void Paint(Target const& target, mux::XamlRoot const& root)
            {
                using winrt::Microsoft::UI::Composition::SystemBackdrops::SystemBackdropTheme;
                auto was = GetDefaultSystemBackdropConfiguration(target, root);
                bool light = was && was.Theme() == SystemBackdropTheme::Light;
                config.Theme(light ? SystemBackdropTheme::Light : SystemBackdropTheme::Dark);
                bool alt = kind == L"micaAlt";
                Color tint = color ? *color : light ? (alt ? Color{ 255, 0xDA, 0xDA, 0xDA } : Color{ 255, 0xF3, 0xF3, 0xF3 })
                                                    : (alt ? Color{ 255, 0x0A, 0x0A, 0x0A } : Color{ 255, 0x20, 0x20, 0x20 });
                auto set = [&](auto const& c, float much, float brightness)
                {
                    c.TintColor(tint);
                    c.FallbackColor(tint);
                    c.TintOpacity(much);
                    c.LuminosityOpacity(brightness);
                };
                if (acrylic) set(acrylic, color ? 0.6f : 0.15f, 0.85f);
                else set(mica, color ? 0.7f : light ? 0.25f : 0.4f, 0.82f);
            }

            void OnTargetConnected(Target const& target, mux::XamlRoot const& root)
            {
                Guarded(L"window backdrop connection", [&]
                {
                    SystemBackdropT::OnTargetConnected(target, root);
                    Paint(target, root);
                    if (acrylic) { acrylic.AddSystemBackdropTarget(target); acrylic.SetSystemBackdropConfiguration(config); }
                    else { mica.AddSystemBackdropTarget(target); mica.SetSystemBackdropConfiguration(config); }
                });
            }

            void OnDefaultSystemBackdropConfigurationChanged(Target const& target, mux::XamlRoot const& root)
            {
                Guarded(L"window backdrop theme", [&] { Paint(target, root); });
            }

            void OnTargetDisconnected(Target const& target)
            {
                Guarded(L"window backdrop removal", [&]
                {
                    if (acrylic) acrylic.RemoveSystemBackdropTarget(target);
                    else mica.RemoveSystemBackdropTarget(target);
                    SystemBackdropT::OnTargetDisconnected(target);
                });
            }
        };

        mux::Media::SystemBackdrop MakeBackdrop(std::wstring const& kind = L"", std::optional<winrt::Windows::UI::Color> color = std::nullopt)
        {
            // WinUI supplies theme, activation, policy fallback and the OS material recipe.
            if (kind.empty() && !color) return mux::Media::MicaBackdrop();
            namespace sb = winrt::Microsoft::UI::Composition::SystemBackdrops;
            if (kind == L"acrylic" ? !sb::DesktopAcrylicController::IsSupported() : !sb::MicaController::IsSupported()) return mux::Media::MicaBackdrop();
            return winrt::make<WindowBackdrop>(kind, color).as<mux::Media::SystemBackdrop>();
        }

        // False when asked to change the look in place and the new one has other keys than the
        // one before: the window is to be built again.
        bool ApplyWindowLook(mux::FrameworkElement const& root, bool inPlace = false)
        {
            std::vector<std::pair<std::wstring, winrt::Windows::UI::Color>> want;
            auto w = g.data.GetNamedObject(L"window", JsonObject());
            std::wstring theme = w.GetNamedString(L"theme", L"").c_str(), backdrop = w.GetNamedString(L"backdrop", L"").c_str(), accent = w.GetNamedString(L"accent", L"").c_str();
            g_lookSig = WindowLookSig();
            HIGHCONTRAST hc{ sizeof(hc) };
            SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof(hc), &hc, 0);
            bool contrast = hc.dwFlags & HCF_HIGHCONTRASTON;
            // A color preset: its own light or dark theme and accent.
            JsonObject pal{ nullptr };
            if (auto v = w.GetNamedValue(L"colors", JsonValue::CreateNullValue()); !contrast && v.ValueType() == JsonValueType::Object) pal = v.GetObject();
            if (pal)
            {
                theme = pal.GetNamedBoolean(L"dark", true) ? L"dark" : L"light";
                if (std::wstring a = pal.GetNamedString(L"accent", L"").c_str(); IsHex(a)) accent = a;
            }
            root.RequestedTheme(theme == L"light" ? mux::ElementTheme::Light : theme == L"dark" ? mux::ElementTheme::Dark : mux::ElementTheme::Default);
            bool dark = theme == L"dark" || (theme != L"light" && SystemDark());
            Guarded(L"settings look: caption buttons", [&]
            {
                // (Windows draws them for its own theme: for another, in that one's colors.)
                auto tb = g.window.AppWindow().TitleBar();
                using winrt::Windows::Foundation::IReference;
                using C = winrt::Windows::UI::Color;
                if (theme.empty())
                {
                    tb.ButtonForegroundColor(nullptr);
                    tb.ButtonHoverForegroundColor(nullptr);
                    tb.ButtonPressedForegroundColor(nullptr);
                    tb.ButtonHoverBackgroundColor(nullptr);
                    tb.ButtonPressedBackgroundColor(nullptr);
                    tb.ButtonInactiveForegroundColor(nullptr);
                }
                else
                {
                    uint8_t f = dark ? 255 : 0;
                    C fg = pal ? ArgbColor(pal.GetNamedString(L"text", L"").c_str()) : C{ 255, f, f, f };
                    tb.ButtonForegroundColor(IReference<C>(fg));
                    tb.ButtonHoverForegroundColor(IReference<C>(fg));
                    tb.ButtonPressedForegroundColor(IReference<C>(fg));
                    tb.ButtonHoverBackgroundColor(IReference<C>(C{ (uint8_t)(dark ? 0x15 : 0x0F), f, f, f }));
                    tb.ButtonPressedBackgroundColor(IReference<C>(C{ (uint8_t)(dark ? 0x0B : 0x0A), f, f, f }));
                    tb.ButtonInactiveForegroundColor(IReference<C>(C{ 0x80, f, f, f }));
                }
                tb.ButtonBackgroundColor(IReference<C>(winrt::Windows::UI::Colors::Transparent()));
                tb.ButtonInactiveBackgroundColor(IReference<C>(winrt::Windows::UI::Colors::Transparent()));
            });
            std::wstring paint = pal ? pal.GetNamedString(L"bg", L"").c_str() : L"";
            if (backdrop + paint != g_backdrop)
                Guarded(L"settings look: backdrop", [&]
                {
                    g_backdrop = backdrop + paint;
                    g.window.SystemBackdrop(MakeBackdrop(backdrop, IsHex(paint) ? std::optional(ArgbColor(paint.c_str())) : std::nullopt));
                });
            if (pal)
                Guarded(L"settings look: palette", [&]
                {
                    // (Its background is the backdrop's color.) Each of WinUI's grays (NeutralKeys.h)
                    // in its tone: ink (white on dark, black on light) becomes its text color,
                    // other grays fall between its background and its text as they fall between
                    // Windows' (#202020 or #F3F3F3) and the ink.
                    using C = winrt::Windows::UI::Color;
                    C bg = ArgbColor(pal.GetNamedString(L"bg", L"").c_str()), ink = ArgbColor(pal.GetNamedString(L"text", L"").c_str());
                    C paper = dark ? C{ 255, 0, 0, 0 } : C{ 255, 255, 255, 255 };
                    double baseV = dark ? 0x20 : 0xF3, inkV = dark ? 255 : 0, paperV = dark ? 0 : 255;
                    auto tone = [&](unsigned argb)
                    {
                        uint8_t a = (uint8_t)(argb >> 24), v = (uint8_t)argb;
                        C c;
                        if (a < 255 && v == (uint8_t)inkV) c = ink;
                        else if (a < 255 && v == (uint8_t)paperV) c = paper;
                        else if ((v - baseV) / (inkV - baseV) >= 0) c = MixColor(bg, ink, std::min(1.0, (v - baseV) / (inkV - baseV)));
                        else c = MixColor(bg, paper, std::min(1.0, (v - baseV) / (paperV - baseV)));
                        c.A = a;
                        return c;
                    };
                    // Colors set by hand, on the brushes they are (and every key that comes to one).
                    std::map<std::wstring, C> own;
                    auto ownColor = w.GetNamedObject(L"own", JsonObject());
                    auto set = [&](const wchar_t* role, std::initializer_list<std::pair<const wchar_t*, double>> brushes)
                    {
                        std::wstring v = ownColor.GetNamedString(role, L"").c_str();
                        if (!IsHex(v)) return;
                        // (Each brush: the color, or that far toward the background.)
                        for (auto const& [b, t] : brushes) own[b] = MixColor(ArgbColor(v), bg, t);
                    };
                    set(L"subtext", { { L"TextFillColorSecondaryBrush", 0 }, { L"TextFillColorTertiaryBrush", 0.3 } });
                    set(L"hover", { { L"SubtleFillColorSecondaryBrush", 0 }, { L"ControlFillColorSecondaryBrush", 0 }, { L"SubtleFillColorTertiaryBrush", 0.4 } });
                    set(L"separator", { { L"CardStrokeColorDefaultBrush", 0 }, { L"CardStrokeColorDefaultSolidBrush", 0 }, { L"DividerStrokeColorDefaultBrush", 0 }, { L"SurfaceStrokeColorDefaultBrush", 0 } });
                    set(L"card", { { L"CardBackgroundFillColorDefaultBrush", 0 }, { L"CardBackgroundFillColorSecondaryBrush", 0.25 } });
                    // Use the canonical brush's opacity for all its aliases. An explicit
                    // subtext color is already in own and wins over the automatic one.
                    if (!ownColor.HasKey(L"text"))
                        for (auto const& k : kNeutralKeys)
                        {
                            if (wcscmp(k.key, k.base) != 0) continue;
                            double minimum = wcscmp(k.base, L"TextFillColorPrimaryBrush") == 0 ? 4.5
                                           : wcscmp(k.base, L"TextFillColorSecondaryBrush") == 0 ? 4.0
                                           : wcscmp(k.base, L"TextFillColorTertiaryBrush") == 0 ? 3.0 : 0.0;
                            if (minimum) own.emplace(k.base, ReadableText(tone(dark ? k.dark : k.light), bg, minimum));
                        }
                    for (auto const& k : kNeutralKeys)
                        if (unsigned v = dark ? k.dark : k.light)
                        {
                            auto o = own.find(k.base);
                            want.emplace_back(k.key, o != own.end() ? o->second : tone(v));
                        }
                });
            Guarded(L"settings look: outline", [&] { ApplyOutline(root, contrast); });
            if (IsHex(accent) && !contrast)
                Guarded(L"settings look: accent", [&]
            {
                using C = winrt::Windows::UI::Color;
                C c = ArgbColor(accent), white{ 255, 255, 255, 255 }, black{ 255, 0, 0, 0 };
                // As Windows makes its accent's shades: lighter on dark, darker on light.
                C fill = dark ? MixColor(c, white, 0.45) : MixColor(c, black, 0.12);
                auto alpha = [](C x, uint8_t a) { x.A = a; return x; };
                C bg = pal ? ArgbColor(pal.GetNamedString(L"bg", L"").c_str())
                           : dark ? C{ 255, 32, 32, 32 } : C{ 255, 243, 243, 243 };
                std::map<std::wstring, C> base{
                    { L"AccentFillColorDefaultBrush", fill }, { L"AccentFillColorSecondaryBrush", alpha(fill, 0xE6) }, { L"AccentFillColorTertiaryBrush", alpha(fill, 0xCC) },
                    { L"AccentAAFillColorDefaultBrush", fill }, { L"AccentFillColorSelectedTextBackgroundBrush", c },
                    { L"AccentTextFillColorPrimaryBrush", ReadableText(dark ? MixColor(c, white, 0.7) : MixColor(c, black, 0.35), bg, 4.5) },
                    { L"AccentTextFillColorSecondaryBrush", ReadableText(dark ? MixColor(c, white, 0.7) : MixColor(c, black, 0.5), bg, 4.5) },
                    { L"AccentTextFillColorTertiaryBrush", ReadableText(dark ? MixColor(c, white, 0.45) : MixColor(c, black, 0.12), bg, 3.0) },
                    { L"TextOnAccentFillColorPrimaryBrush", RelativeLuminance(fill) > 0.179 ? black : white } };
                for (auto const& k : kAccentKeys)
                    if (auto it = base.find(k.base); it != base.end()) want.emplace_back(k.key, it->second);
            });
            std::set<std::wstring> keys;
            for (auto const& kc : want) keys.insert(kc.first);
            bool same = g_lookRoot.get() == root;
            if (inPlace && (!same || keys != g_lookKeys)) return false;
            return Guarded(L"settings look: brushes", [&]
            {
                auto r = root.Resources();
                if (same)
                    for (auto const& k : g_lookKeys)
                        if (!keys.count(k)) r.Remove(winrt::box_value(k));
                for (auto const& [k, c] : want)
                {
                    auto& b = g_lookBrushes[k];
                    if (!b) b = mux::Media::SolidColorBrush(c);
                    else if (b.Color() != c) b.Color(c);
                    if (!same || !g_lookKeys.count(k)) r.Insert(winrt::box_value(k), b);
                }
                g_lookKeys = std::move(keys);
                g_lookRoot = root;
            });
        }

        // The window's look changed while its page stays: put in where it is, the brushes' colors
        // changed (see g_lookBrushes). Built again, the page showed a frame at another scroll
        // position, its toggles gray, as an accent was picked. (Another set of keys: built again.)
        bool RestyleInPlace()
        {
            auto root = g.window.Content().try_as<mux::FrameworkElement>();
            if (!root) return false;
            double t0 = NowMs();
            if (bool ok = false; !Guarded(L"settings look in place", [&] { ok = ApplyWindowLook(root, true); }) || !ok)
                return false;
            if (!Refresh()) return false;
            // (Colors painted from code take the new accent and grays too.)
            PaintStyle(root);
            PaintSel();
            PaintMenu();
            PaintNums();
            PaintColors();
            PaintPresets();
            Log(L"settings: the window's look changed in place in %.1f ms", NowMs() - t0);
            return true;
        }

        void Build()
        {
            if (!g.window) return;
            TellPage();
            SmoothSoon();
            // The same page keeps its scroll position across refreshes; another page starts at the top.
            double scroll = 0;
            if (g.page == g.builtPage)
                if (auto old = g.window.Content().try_as<mux::FrameworkElement>())
                    if (auto nav = Find<muxc::NavigationView>(old, L"Nav"))
                        if (auto shown = nav.Content().try_as<mux::FrameworkElement>())
                            if (auto sv = Find<muxc::ScrollViewer>(shown, L"Scroll")) scroll = sv.VerticalOffset();
            mux::FrameworkElement root{ nullptr };
            double tm = NowMs();
            std::wstring page;
            double tl = 0;
            // (A page on its way in by SwitchPage is not shown anymore: this is.)
            if (g.switchTimer) g.switchTimer.Stop();
            g_nextPage = nullptr;
            g.changedMeanwhile = false;
            if (!Guarded(L"page XAML", [&]
                {
                    page = PageXaml(CurrentPage(), false);
                    tl = NowMs();
                    root = LoadXaml(BuildXaml(page));
                }))
                return;
            if (Timing())
                Log(L"settings timing: markup made in %.1f ms, read in %.1f ms", tl - tm, NowMs() - tl);
            g.wiring = true;
            ++g.fillGen;
            g.fillPending = 0;
            if (g.fillTimer) { g.fillTimer.Stop(); g.fillTimer = nullptr; }
            EndCards(false);
            g.gone.clear();
            g.lazyRoots.clear();
            g.builtPage = g.page;
            g.movedNames = nullptr;
            g.moved = false;
            g.shownXaml = std::move(page);
            g.stringsSig = g.data.GetNamedObject(L"strings", JsonObject()).Stringify().c_str();
            ApplyWindowLook(root);
            KeepForNow(g.window.Content(), g.window.DispatcherQueue());
            g.window.Content(root);
            g.window.SetTitleBar(Find<mux::UIElement>(root, L"TitleBar"));
            Wire(root);
            WireHistory(root);
            if (scroll == 0 && g.focusExp.empty()) DeferLater(root);
            // Bring the requested group or card into view.
            mux::FrameworkElement focus{ nullptr };
            if (!g.focusExp.empty())
                focus = Find<mux::FrameworkElement>(root, g.focusExp);
            g.focusExp.clear();
            // Control events raised while the tree loads (initial selection) are not changes.
            winrt::weak_ref<mux::FrameworkElement> weakRoot{ root };
            winrt::weak_ref<mux::FrameworkElement> weakFocus{ focus };
            root.Loaded(Here([weakRoot, scroll, weakFocus](auto&&, auto&&)
            {
                auto root = weakRoot.get();
                if (!root) return;
                // Where it was, before it is first drawn (not a frame at the top first).
                if (auto sv = scroll > 0 && !weakFocus.get() ? Find<muxc::ScrollViewer>(root, L"Scroll") : muxc::ScrollViewer{ nullptr })
                    sv.ChangeView(nullptr, scroll, nullptr, true);
                root.DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, Here([weakFocus]
                {
                    if (auto focus = weakFocus.get()) BringToTop(focus);
                    if (!g.fillPending) g.wiring = false;
                }));
             }));
        }

        // The data changed while a page was being switched: the page is brought up to it.
        void Update()
        {
            if (!g.window) return;
            if (g.stringsSig != std::wstring(g.data.GetNamedObject(L"strings", JsonObject()).Stringify().c_str()) ||
                !(g_lookSig == WindowLookSig() ? Refresh() : RestyleInPlace()))
                Build();
        }

        // Tests (DBX_SETTINGS_TIMING=1): when the window opened at `t0` is first drawn and when the
        // pictures of its page are in.
        void TimeOpen(double t0)
        {
            if (!Timing()) return;
            auto root = g.window.Content().try_as<mux::FrameworkElement>();
            if (!root) return;
            Log(L"settings timing: page markup %zu chars", g.shownXaml.size());
            auto frame = std::make_shared<winrt::event_token>();
            *frame = mux::Media::CompositionTarget::Rendered([t0, frame](auto&&, auto&&)
                {
                    mux::Media::CompositionTarget::Rendered(*frame);
                    Log(L"settings timing: first frame at %.0f ms", NowMs() - t0);
                });
            root.Loaded(Here([t0](auto&& sender, auto&&)
                {
                    auto left = std::make_shared<int>(0);
                    int total = 0;
                    std::function<void(mux::DependencyObject const&)> walk = [&](mux::DependencyObject const& o)
                    {
                        auto bmp = [&](mux::Media::Brush const& b)
                        {
                            auto ib = b ? b.try_as<mux::Media::ImageBrush>() : nullptr;
                            auto bi = ib ? ib.ImageSource().try_as<mux::Media::Imaging::BitmapImage>() : nullptr;
                            if (!bi) return;
                            total++;
                            if (bi.PixelWidth() > 0) return;
                            ++*left;
                            bi.ImageOpened(Here([t0, left](auto&&, auto&&)
                                {
                                    if (--*left == 0) Log(L"settings timing: all pictures in at %.0f ms", NowMs() - t0);
                                }));
                        };
                        if (auto b = o.try_as<muxc::Border>()) bmp(b.Background());
                        int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
                        for (int i = 0; i < n; i++) walk(mux::Media::VisualTreeHelper::GetChild(o, i));
                    };
                    walk(sender.template as<mux::DependencyObject>());
                    Log(L"settings timing: loaded at %.0f ms, %d picture(s), %d still loading", NowMs() - t0, total, *left);
                 }));
        }

        // Tests (DBX_SETTINGS_SHOTS=<folder>): every page in turn, drawn by XAML itself into
        // <folder>\<page>.bmp (the window as it shows) and <page>_all.bmp (the whole page), since
        // Windows draws no window on a desktop nobody looks at (PrintWindow gave black there).
        // Each page's markup and reading time are logged too: what a refresh paid for it.
        std::wstring ShotsDir()
        {
            wchar_t b[MAX_PATH]{};
            return GetEnvironmentVariableW(L"DBX_SETTINGS_SHOTS", b, MAX_PATH) ? std::wstring(b) : std::wstring();
        }

        winrt::fire_and_forget ShotOf(mux::UIElement e, std::wstring path)
        {
            try
            {
                mux::Media::Imaging::RenderTargetBitmap rtb;
                co_await rtb.RenderAsync(e);
                auto buf = co_await rtb.GetPixelsAsync();
                int w = rtb.PixelWidth(), h = rtb.PixelHeight();
                if (w <= 0 || h <= 0 || buf.Length() < (uint32_t)(w * h * 4)) { Log(L"settings shot: %s: nothing drawn", path.c_str()); co_return; }
                BITMAPFILEHEADER fh{};
                BITMAPINFOHEADER ih{};
                ih.biSize = sizeof(ih); ih.biWidth = w; ih.biHeight = -h; ih.biPlanes = 1; ih.biBitCount = 32; ih.biCompression = BI_RGB;
                fh.bfType = 0x4D42; fh.bfOffBits = sizeof(fh) + sizeof(ih); fh.bfSize = fh.bfOffBits + (DWORD)(w * h * 4);
                FILE* f = nullptr;
                if (_wfopen_s(&f, path.c_str(), L"wb") || !f) co_return;
                fwrite(&fh, sizeof(fh), 1, f);
                fwrite(&ih, sizeof(ih), 1, f);
                fwrite(buf.data(), 1, (size_t)w * h * 4, f);
                fclose(f);
                Log(L"settings shot: %s %dx%d", path.c_str(), w, h);
            }
            catch (winrt::hresult_error const& ex) { Log(L"settings shot: %s: %s", path.c_str(), ex.message().c_str()); }
        }

        // Tests (DBX_SETTINGS_DRAG=<slider names, comma-separated>): once each slider is on the
        // page (a test opens its group), it is moved from its minimum to its maximum and back in
        // 60 steps 10 ms apart, as a drag moves it; the log says what was sent (with
        // DBX_SETTINGS_TIMING: "settings timing: sent").
        void DragTest()
        {
            wchar_t v[512]{};
            if (!GetEnvironmentVariableW(L"DBX_SETTINGS_DRAG", v, 512) || !g.window) return;
            auto names = std::make_shared<std::vector<std::wstring>>();
            for (wchar_t* ctx = nullptr, *t = wcstok_s(v, L",", &ctx); t; t = wcstok_s(nullptr, L",", &ctx)) names->push_back(t);
            auto step = std::make_shared<int>(-1);
            auto timer = g.window.DispatcherQueue().CreateTimer();
            timer.Interval(std::chrono::milliseconds(500));
            timer.IsRepeating(true);
            timer.Tick(Here([names, step](auto&& sender, auto&&)
                {
                    auto t = sender.template as<winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer>();
                    if (names->empty() || !g.window) { t.Stop(); Log(L"settings drag: all done"); return; }
                    auto it = g_sliders.find(names->front());
                    if (it == g_sliders.end() || !it->second.slider.IsLoaded()) return;
                    auto s = it->second.slider;
                    if (*step < 0)
                    {
                        Log(L"settings drag: %s from %g, %g..%g", names->front().c_str(), s.Value(), s.Minimum(), s.Maximum());
                        t.Interval(std::chrono::milliseconds(10));
                    }
                    int i = ++*step;
                    double f = i <= 30 ? i / 30.0 : (60 - i) / 30.0;
                    s.Value(s.Minimum() + (s.Maximum() - s.Minimum()) * f);
                    if (i >= 60)
                    {
                        Log(L"settings drag: %s done", names->front().c_str());
                        names->erase(names->begin());
                        *step = -1;
                        t.Interval(std::chrono::milliseconds(500));
                    }
                }));
            timer.Start();
            g.dragTimer = timer;
        }

        // (DBX_SETTINGS_SHOTS_PAGES=<tags, comma-separated>: only those pages.)
        bool TourWants(const wchar_t* tag)
        {
            wchar_t v[1024]{};
            if (!GetEnvironmentVariableW(L"DBX_SETTINGS_SHOTS_PAGES", v, 1024)) return true;
            return (L"," + std::wstring(v) + L",").find(L"," + std::wstring(tag) + L",") != std::wstring::npos;
        }

        // Tests (DBX_SETTINGS_FLIP=1, with the tour): every switch turned and every list's choices
        // picked on each page, then put back; after each the page that is there must be what a
        // page made anew from its markup would be. The log says how each change was shown.
        // (`turned`: the one just turned; the core does not say back what it was told.)
        std::wstring Unlike(mux::UIElement const& e, Node const& n, const std::wstring& turned)
        {
            std::wstring type = winrt::get_class_name(e).c_str();
            type = type.substr(type.rfind(L'.') + 1);
            if (type != n.tag) return type + L" for " + n.key;
            if (Gone(e)) return n.key + L" had left";
            if (auto t = e.try_as<muxc::TextBlock>(); t && !n.attr(L"x:Name"))
                if (auto v = n.attr(L"Text"); v && t.Text() != AttrText(*v)) return L"text " + std::wstring(t.Text().c_str()) + L" for " + *v;
            if (auto t = e.try_as<muxc::ToggleSwitch>()) return t.Name() == turned || t.IsOn() == (n.attr(L"IsOn") != nullptr) ? L"" : L"switch " + n.key;
            if (auto v = n.attr(L"AutomationProperties.HelpText"); v && mux::Automation::AutomationProperties::GetHelpText(e) != AttrText(*v)) return L"help text of " + n.key;
            std::vector<Node const*> kids;
            for (auto const& k : n.kids) if (!k.part()) kids.push_back(&k);
            std::vector<mux::UIElement> live;
            if (n.tag == L"StackPanel" || n.tag == L"Grid") for (auto const& k : e.as<muxc::Panel>().Children()) live.push_back(k);
            else if (auto b = e.try_as<muxc::Border>()) { if (b.Child()) live.push_back(b.Child()); }
            else if (auto x = e.try_as<muxc::Expander>()) { if (!x.IsExpanded()) return L""; live.push_back(x.Content().try_as<mux::UIElement>()); }
            else if (n.tag == L"ContentControl") live.push_back(e.as<muxc::ContentControl>().Content().try_as<mux::UIElement>());
            else return L"";
            if (live.size() != kids.size()) return n.key + L": " + std::to_wstring(live.size()) + L" in it, not " + std::to_wstring(kids.size());
            for (size_t i = 0; i < live.size(); i++)
                if (auto w = Unlike(live[i], *kids[i], turned); !w.empty()) return w;
            return L"";
        }

        winrt::fire_and_forget FlipPage(std::function<void()> then)
        {
            State* mine = g_cur;
            winrt::apartment_context ui;
            struct Flip { std::wstring name; int to; };
            std::vector<Flip> flips;
            wchar_t only[128]{};
            GetEnvironmentVariableW(L"DBX_SETTINGS_FLIP_ONLY", only, 128);
            for (size_t p = 0; (p = g.shownXaml.find(L"x:Name=\"", p)) != std::wstring::npos;)
            {
                TagRef t = TagAround(g.shownXaml, p);
                p += 8;
                std::wstring name = g.shownXaml.substr(p, g.shownXaml.find(L'"', p) - p);
                // (Not what reaches outside this window, or makes it anew.)
                if (name == L"Autostart" || name == L"ExplorerMenus" || name == L"Language" || name.rfind(L"Update", 0) == 0 || name.rfind(L"Win", 0) == 0 || name.rfind(L"Telemetry", 0) == 0 || name.rfind(L"HomeT_", 0) == 0) continue;
                if (only[0] && name != only) continue;
                if (t.el == L"ToggleSwitch") flips.push_back({ name, -1 });
                else if (t.el == L"ComboBox") for (int i = 0; i < 4; i++) flips.push_back({ name, i });
            }
            const wchar_t* page = CurrentPage()->tag;
            int n = 0, bad = 0;
            for (auto const& f : flips)
                for (bool back : { false, true })
                {
                    static int was = 0;
                    bool did = false;
                    {
                        UseState u(mine);
                        if (!g.window) co_return;
                        auto body = ShownBody();
                        auto o = body ? Find<muxc::Control>(body, f.name) : nullptr;
                        if (o && o.IsEnabled())
                        {
                            if (auto t = o.try_as<muxc::ToggleSwitch>()) { t.IsOn(!t.IsOn()); did = true; }
                            else if (auto cb = o.try_as<muxc::ComboBox>())
                            {
                                if (!back) was = cb.SelectedIndex();
                                int to = back ? was : f.to;
                                if (to >= 0 && to < (int)cb.Items().Size() && to != cb.SelectedIndex()) { cb.SelectedIndex(to); did = true; }
                            }
                        }
                    }
                    if (!did) continue;
                    if (only[0])
                        for (int k = 0; k < 14; k++)
                        {
                            { UseState u(mine); if (auto body = ShownBody()) ShotOf(body, ShotsDir() + L"\\flip" + (back ? L"B" : L"A") + std::to_wstring(100 + k) + L".bmp"); }
                            co_await winrt::resume_after(std::chrono::milliseconds(28));
                            co_await ui;
                        }
                    co_await winrt::resume_after(std::chrono::milliseconds(170));
                    co_await ui;
                    {
                        UseState u(mine);
                        if (!g.window) co_return;
                        EndCards();
                        if (auto body = ShownBody())
                        {
                            std::wstring why;
                            Guarded(L"flip", [&] { size_t i = 0; Node all = ReadNode(g.shownXaml, i); if (auto b = NodeNamed(all, L"PageBody")) why = Unlike(body, *b, f.name); });
                            n++;
                            if (!why.empty()) { bad++; Log(L"settings flip: %s: %s %d%s: WRONG: %s", page, f.name.c_str(), f.to, back ? L" back" : L"", why.c_str()); }
                        }
                    }
                }
            { UseState u(mine); Log(L"settings flip: page %s: %d changes, %d wrong", page, n, bad); then(); }
        }

        void TourNext(size_t i)
        {
            if (!g.window) return;
            while (i < std::size(kPages) && !TourWants(kPages[i].tag)) i++;
            if (i >= std::size(kPages)) { Log(L"settings tour: done"); return; }
            g.page = kPages[i].tag;
            g.focusExp.clear();
            // Optional fixture check: exercise the same groups Settings search indexes.
            if (GetEnvironmentVariableW(L"DBX_SETTINGS_SHOTS_EXPAND", nullptr, 0))
            {
                if (g.index.empty()) BuildIndex();
                for (auto const& e : g.index)
                    if (e.page == g.page) ExpandForSearch(e.group);
                for (auto name : { L"BsLookSurface", L"BsLookTitles", L"BsLookControls" }) g.lookGroups.insert(name);
            }
            // The first box or widget in the fixture.
            if (g.page == L"boxsettings")
                for (auto const& b : g.data.GetNamedArray(L"boxes", JsonArray()))
                    if (b.ValueType() == JsonValueType::Object) { g.faceBox = (long long)b.GetObject().GetNamedNumber(L"id", 0); g.faceTab = OpenTab(g.data, g.faceBox); break; }
            if (g.page == L"widgetsettings")
            {
                auto list = g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedArray(L"list", JsonArray());
                g.faceWidget = list.Size() ? (long long)list.GetObjectAt(0).GetNamedNumber(L"id") : 0;
            }
            if (g.page == L"welcome") g.setup = {};
            Build();
            FitFace(false);
            auto t = g.window.DispatcherQueue().CreateTimer();
            t.IsRepeating(false);
            // (DBX_SETTINGS_SHOTS_WAIT=<ms>: how long each page shows before its shot.)
            wchar_t wait[32]{};
            int ms = GetEnvironmentVariableW(L"DBX_SETTINGS_SHOTS_WAIT", wait, 32) ? std::max(500, _wtoi(wait)) : 2600;
            t.Interval(std::chrono::milliseconds(ms));
            g.tourTimers.push_back(t);
            t.Tick(Here([i](auto&& sender, auto&&)
                {
                    sender.template as<winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer>().Stop();
                    auto root = g.window ? g.window.Content().try_as<mux::FrameworkElement>() : nullptr;
                    if (!root) return;
                    std::wstring dir = ShotsDir();
                    ShotOf(root, dir + L"\\" + kPages[i].tag + L".bmp");
                    if (auto body = Find<mux::UIElement>(root, L"PageBody")) ShotOf(body, dir + L"\\" + kPages[i].tag + L"_all.bmp");
                    // What a refresh of this page reads (see Refresh).
                    double t0 = NowMs();
                    std::wstring x = PageXaml(CurrentPage(), false);
                    double t1 = NowMs();
                    Guarded(L"tour", [&] { LoadXaml(x); });
                    Log(L"settings tour: page %s: %zu chars, markup %.1f ms, read %.1f ms", g.page.c_str(), x.size(), t1 - t0, NowMs() - t1);
                    if (GetEnvironmentVariableW(L"DBX_SETTINGS_FLIP", nullptr, 0))
                    {
                        FlipPage(Here([i] { Guarded(L"tour", [i] { TourNext(i + 1); }); }));
                        return;
                    }
                    // (Tests: DBX_SETTINGS_BAR=<text's key>: the Undo bar on each page, coming, there and gone.)
                    if (wchar_t bar[64]{}; GetEnvironmentVariableW(L"DBX_SETTINGS_BAR", bar, 64))
                    {
                        static const std::wstring key = bar;
                        ShowUndoBar(key.c_str());
                        auto watch = g.window.DispatcherQueue().CreateTimer();
                        watch.Interval(std::chrono::milliseconds(120));
                        g.tourTimers.push_back(watch);
                        watch.Tick(Here([i, k = std::make_shared<int>(0), dir](auto&& s, auto&&)
                            {
                                auto root = g.window ? g.window.Content().try_as<mux::FrameworkElement>() : nullptr;
                                auto b = UndoBarOf();
                                if (!root || !b) return;
                                int n = ++*k;
                                if (n <= 3 || n == 20 || n == 40 || n == 68 || n == 74) ShotOf(root, dir + L"\\" + kPages[i].tag + L"_bar" + std::to_wstring(100 + n) + L".bmp");
                                bool gone = b.Visibility() == mux::Visibility::Collapsed;
                                if (!gone && n < 100) return;
                                Log(L"settings bar: %s after %d ms", gone ? L"gone" : L"STILL THERE", n * 120);
                                s.template as<winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer>().Stop();
                                Guarded(L"tour", [i] { TourNext(i + 1); });
                            }));
                        watch.Start();
                        return;
                    }
                    auto next = g.window.DispatcherQueue().CreateTimer();
                    next.IsRepeating(false);
                    next.Interval(std::chrono::milliseconds(900));
                    g.tourTimers.push_back(next);
                    next.Tick(Here([i](auto&& s, auto&&) { s.template as<winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer>().Stop(); Guarded(L"tour", [i] { TourNext(i + 1); }); }));
                    next.Start();
                 }));
            t.Start();
        }

        // Keeps the settings window at least 640 x 500 (at 100% scale), like Windows Settings keeps
        // room for its navigation and a card.
        LRESULT CALLBACK MinSizeProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR id, DWORD_PTR ref)
        {
            UseState here(reinterpret_cast<State*>(ref));
            if (msg == WM_GETMINMAXINFO)
            {
                LRESULT r = DefSubclassProc(hwnd, msg, wp, lp);
                UINT dpi = GetDpiForWindow(hwnd);
                auto mmi = reinterpret_cast<MINMAXINFO*>(lp);
                bool face = IsFace(g.page);
                mmi->ptMinTrackSize.x = std::max<LONG>(mmi->ptMinTrackSize.x, MulDiv(face ? 460 : 640, dpi, 96));
                mmi->ptMinTrackSize.y = std::max<LONG>(mmi->ptMinTrackSize.y, MulDiv(face ? 420 : 500, dpi, 96));
                return r;
            }
            if (msg == WM_SIZE && (wp == SIZE_MAXIMIZED || wp == SIZE_RESTORED) && g.window)
                if (auto root = g.window.Content().try_as<mux::FrameworkElement>()) FitOutlineCorners(root);
            if (msg == WM_NCDESTROY) RemoveWindowSubclass(hwnd, MinSizeProc, id);
            return DefSubclassProc(hwnd, msg, wp, lp);
        }

        // The app's icon (one for all windows: one was left behind by each).
        HICON AppIcon()
        {
            static HICON ico = (HICON)LoadImageW(GetModuleHandleW(nullptr), MAKEINTRESOURCEW(1), IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_SHARED);
            return ico;
        }

        // A message taken for one of the windows (input above all): its state is `g` from then on.
        LRESULT CALLBACK AimHook(int code, WPARAM wp, LPARAM lp)
        {
            if (code == HC_ACTION && !g_stateDepth)
                if (HWND h = reinterpret_cast<MSG*>(lp)->hwnd)
                {
                    HWND root = GetAncestor(h, GA_ROOT);
                    for (auto const& s : g_states)
                        if (s->hwnd && s->hwnd == root) { g_cur = s.get(); break; }
                }
            return CallNextHookEx(nullptr, code, wp, lp);
        }

        // A window where `hwnd` (unseen) is, showing it live: the client area is all of it.
        HWND MakeStandIn(HWND hwnd)
        {
            BOOL motion = TRUE;
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &motion, 0);
            RECT all{}, seen{};
            if (!motion || !GetWindowRect(hwnd, &all) || FAILED(DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &seen, sizeof(seen)))) return nullptr;
            static ATOM cls = []
            {
                WNDCLASSW wc{};
                wc.lpfnWndProc = [](HWND h, UINT m, WPARAM w, LPARAM l) -> LRESULT { return m == WM_NCCALCSIZE && w ? 0 : DefWindowProcW(h, m, w, l); };
                wc.hInstance = GetModuleHandleW(nullptr);
                wc.lpszClassName = L"DeskboxesStandIn";
                return RegisterClassW(&wc);
            }();
            int w = seen.right - seen.left, h = seen.bottom - seen.top;
            // (Not a tool window: Windows gives those no motion. This style keeps it off the taskbar.)
            HWND s = cls ? CreateWindowExW(WS_EX_NOACTIVATE, MAKEINTATOM(cls), L"", WS_OVERLAPPEDWINDOW, seen.left, seen.top, w, h, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr) : nullptr;
            if (!s) return nullptr;
            // (Asks for its client area again: at its making that is not all of it yet.)
            SetWindowPos(s, nullptr, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            // (All client area, a window has no shadow, unless its frame reaches into that.)
            MARGINS frame{ 0, 0, 0, 1 };
            DwmExtendFrameIntoClientArea(s, &frame);
            BOOL dark = FALSE;
            if (SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark, sizeof(dark)))) DwmSetWindowAttribute(s, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark, sizeof(dark));
            HTHUMBNAIL live{};
            DWM_THUMBNAIL_PROPERTIES tp{};
            tp.dwFlags = DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY;
            tp.rcDestination = { 0, 0, w, h };
            tp.rcSource = { seen.left - all.left, seen.top - all.top, seen.right - all.left, seen.bottom - all.top };
            tp.fVisible = TRUE;
            tp.opacity = 255;
            if (FAILED(DwmRegisterThumbnail(s, hwnd, &live)) || FAILED(DwmUpdateThumbnailProperties(live, &tp)))
            {
                DestroyWindow(s);
                return nullptr;
            }
            return s;
        }

        // Opens a new window with its first picture already in it. Activate alone shows it at once,
        // black until XAML has drawn (about 0.15 s for Settings), and XAML draws only in a window
        // that is shown. So it is shown cloaked until it is drawn. Windows plays its opening motion
        // only the first time a window is shown, cloaked or not, so that is played by a stand-in
        // that shows the window live, and the window takes its place when it is over. The window is
        // seen through meanwhile, not cloaked: Windows has no place for a cloaked one, and its Mica in
        // the stand-in was that of the screen's corner, so the color jumped at the end.
        void OpenDrawn(mux::Window const& window, HWND hwnd)
        {
            SetWindowSubclass(hwnd, LeaveProc, 2, 0);
            auto root = window.Content().try_as<mux::FrameworkElement>();
            BOOL on = TRUE;
            if (IsWindowVisible(hwnd) || !root || FAILED(DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &on, sizeof(on))))
            {
                window.Activate();
                ComeForward(hwnd, L"open already");
                return;
            }
            struct Wait
            {
                winrt::event_token frame{};
                int frames = 0;
                bool loaded = false, done = false;
                winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer late{ nullptr };
            };
            auto st = std::make_shared<Wait>();
            auto open = [st, window, hwnd]
            {
                if (std::exchange(st->done, true)) return;
                mux::Media::CompositionTarget::Rendering(st->frame);
                if (st->late) st->late.Stop();
                st->late = nullptr;
                if (!IsWindow(hwnd)) return;
                RemovePropW(hwnd, kDrawing);
                if (GetPropW(hwnd, kLeaving))  // (closed meanwhile)
                {
                    window.Activate();
                    SendMessageW(hwnd, WM_CLOSE, 0, 0);
                    return;
                }
                window.Activate();
                ComeForward(hwnd, L"opening");
                SetPropW(hwnd, kOpenedAt, reinterpret_cast<HANDLE>(static_cast<UINT_PTR>(GetTickCount())));
                HWND s = MakeStandIn(hwnd);
                if (s && !SeenThrough(hwnd, 0))
                {
                    DestroyWindow(s);
                    s = nullptr;
                }
                BOOL off = FALSE;
                DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &off, sizeof(off));
                if (!s) return;
                // (Its Mica is right from the second frame on.)
                DwmFlush();
                DwmFlush();
                // (With the shadow of the window in front, as the real one has.)
                SendMessageW(s, WM_NCACTIVATE, TRUE, 0);
                SetPropW(hwnd, kStandIn, s);
                bool top = (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
                SetWindowPos(s, top ? HWND_TOPMOST : HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                SetTimer(hwnd, kStandInTimer, 300, nullptr);
            };
            root.Loaded([st](auto&&, auto&&) { st->loaded = true; });
            // (Told before each frame. The small pictures are read by the sixth.)
            st->frame = mux::Media::CompositionTarget::Rendering([st, open](auto&&, auto&&) { if (st->loaded && ++st->frames >= 6) open(); });
            // (Never kept from opening: a frame that does not come is not waited for.)
            st->late = window.DispatcherQueue().CreateTimer();
            st->late.Interval(std::chrono::milliseconds(700));
            st->late.IsRepeating(false);
            st->late.Tick([open, hwnd](auto&&, auto&&)
                {
                    if (IsWindow(hwnd) && !GetPropW(hwnd, kLeaving)) Log(L"window opened without waiting for its first frame");
                    open();
                });
            st->late.Start();
            SetPropW(hwnd, kDrawing, reinterpret_cast<HANDLE>(1));
            window.AppWindow().Show(false);
        }

        void MakeWindow()
        {
            g.window = mux::Window();
            g.window.SystemBackdrop(MakeBackdrop());
            g_backdrop.clear();
            g.window.ExtendsContentIntoTitleBar(true);
            auto aw = g.window.AppWindow();
            g.hwnd = winrt::Microsoft::UI::GetWindowFromWindowId(aw.Id());
            // The app icon (resource 1, res/deskboxes.rc) on the title bar and the taskbar.
            if (HICON ico = AppIcon())
                aw.SetIcon(winrt::Microsoft::UI::GetIconIdFromIcon(ico));
            aw.TitleBar().PreferredHeightOption(winrt::Microsoft::UI::Windowing::TitleBarHeightOption::Tall);
            // ~ Windows Settings' default size, centered on the work area of the pointer's monitor.
            POINT pt{}; GetCursorPos(&pt);
            HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
            MONITORINFO mi{ sizeof(mi) }; GetMonitorInfoW(mon, &mi);
            UINT dpiX = 96, dpiY = 96;
            using GetDpiForMonitorFn = HRESULT(WINAPI*)(HMONITOR, int, UINT*, UINT*);
            if (auto shcore = LoadLibraryExW(L"shcore.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32))
            {
                if (auto f = reinterpret_cast<GetDpiForMonitorFn>(GetProcAddress(shcore, "GetDpiForMonitor"))) f(mon, 0, &dpiX, &dpiY);
                FreeLibrary(shcore);
            }
            int w = MulDiv(1040, dpiX, 96), h = MulDiv(820, dpiX, 96);
            auto& wa = mi.rcWork;
            w = std::min<int>(w, wa.right - wa.left); h = std::min<int>(h, wa.bottom - wa.top);
            aw.MoveAndResize({ wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2, w, h });
            // Not smaller than the navigation and a settings card need.
            SetWindowSubclass(g.hwnd, MinSizeProc, 1, reinterpret_cast<DWORD_PTR>(g_cur));
            // Input for a window: that window's state is the one worked on (see State).
            static HHOOK aim = SetWindowsHookExW(WH_GETMESSAGE, AimHook, nullptr, GetCurrentThreadId());
            (void)aim;
            // Tests (DBX_CRASH_TEST=1): a call on a missing object from the UI queue, as the crashes
            // of 2026-12-05 were: the crash log names the calls that led there (Log.cpp).
            if (GetEnvironmentVariableW(L"DBX_CRASH_TEST", nullptr, 0))
                g.window.DispatcherQueue().TryEnqueue(Here([] { mux::FrameworkElement none{ nullptr }; Log(L"crash test: %f", none.ActualWidth()); }));
            // Tests (DBX_UI_LAG=1): how late the UI thread is (a 10 ms timer's worst lateness and
            // the share of time it was busy, every 2 s): how late clicks and typing are answered.
            if (GetEnvironmentVariableW(L"DBX_UI_LAG", nullptr, 0))
            {
                static winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer lag{ nullptr };
                struct Lag { double last = 0, start = 0, worst = 0, late = 0; int n = 0; };
                auto st = std::make_shared<Lag>();
                lag = g.window.DispatcherQueue().CreateTimer();
                lag.Interval(std::chrono::milliseconds(10));
                lag.Tick(Here([st](auto&&, auto&&)
                    {
                        double now = NowMs();
                        if (st->last > 0)
                        {
                            double over = std::max(0.0, now - st->last - 10.0);
                            st->worst = std::max(st->worst, over);
                            st->late += over;
                            ++st->n;
                        }
                        else st->start = now;
                        st->last = now;
                        if (now - st->start >= 2000)
                        {
                            Log(L"ui lag: worst %.1f ms, late %.0f%% of %d ticks", st->worst, 100.0 * st->late / (now - st->start), st->n);
                            st->worst = st->late = 0; st->n = 0; st->start = now;
                        }
                    }));
                lag.Start();
            }
            g.window.Closed(Here([](auto&&, auto&&)
                {
                    SaveFaceSize();
                    g_sizedFor = L"-";
                    // (A value still waiting to be sent: the last one the user set.)
                    FlushWaiting();
                    g_sendTimer = nullptr;
                    g_sentAt.clear();
                    g.lazyRoots.clear();
                    ++g.fillGen;
                    g.fillPending = 0;
                    if (g.fillTimer) g.fillTimer.Stop();
                    g.fillTimer = nullptr;
                    for (auto& tt : g.tourTimers) if (tt) tt.Stop();
                    g.tourTimers.clear();
                    g.mapXaml.clear();
                    g.mapWall.clear();
                    g.mapBrush = nullptr;
                    if (g.dragTimer) g.dragTimer.Stop();
                    g.dragTimer = nullptr;
                    if (g.switchTimer) g.switchTimer.Stop();
                    g.switchTimer = nullptr;
                    g_nextPage = nullptr;
                    g.changedMeanwhile = false;
                    g.movedNames = nullptr;
                    g_toldPage.clear();
                    if (g.findTimer) g.findTimer.Stop();
                    g.findTimer = nullptr;
                    g.findTitle.clear();
                    g.findGroup.clear();
                    if (g.placeTimer) g.placeTimer.Stop();
                    g.placeTimer = nullptr;
                    if (g.flashTimer) g.flashTimer.Stop();
                    g.flashTimer = nullptr;
                    g.flashEnd = nullptr;
                    // (Its next window is another: see State.)
                    if (!g.face.empty()) g.face = L"closed";
                    if (std::none_of(g_states.begin(), g_states.end(), [](auto const& s) { return s.get() != g_cur && s->window; }))
                    {
                        ReleaseClips();
                        SettingsClosed();
                    }
                    g.window = nullptr; g.hwnd = nullptr; g.builtPage.clear(); g_sel = nullptr; g_menuPreview.reset(); g_sliders.clear(); g_colors.clear(); g_presets.clear(); g_nums.clear(); EndCards(false); g.gone.clear(); g.undo = {};
                    g.index.clear(); g.hits.clear(); g.shownXaml.clear(); g.lastSig.clear(); g.stringsSig.clear(); g.strs.clear(); g.strsOk = false; g.placeList.clear(); g.data = nullptr;
                    g.back.clear(); g.forward.clear();
                    // Drop the per-window theme resources and large page buffers. Let Windows
                    // manage residency of the code shared with the next context menu.
                    g_lookBrushes.clear();
                    g_lookKeys.clear();
                    g_lookRoot = {};
                    g.lookRoot = {};
                    std::wstring().swap(g_mapNext);
                    std::wstring().swap(g_nextXaml);
                    std::wstring().swap(g.mapXaml);
                    std::wstring().swap(g.shownXaml);
                    std::wstring().swap(g.lastSig);
                    std::wstring().swap(g.stringsSig);
                }));
        }
    }

    namespace
    {
        struct Picker
        {
            mux::Window window{ nullptr };
            std::function<void(JsonObject)> send;
            double box = 0;
            std::wstring key, orig;
            bool done = false;
        };
        Picker gp;

        std::wstring Hex(winrt::Windows::UI::Color c)
        {
            wchar_t b[16]; swprintf_s(b, L"#%02X%02X%02X", c.R, c.G, c.B); return b;
        }

        // The color being picked, shown live on the desktop: dragging on the ring changes it for
        // every pointer move, so at most one every 50 ms is sent (the last always; the final one
        // says it all and goes at once).
        JsonObject g_pickWaiting{ nullptr };
        double g_pickAt = -1e9;
        winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer g_pickTimer{ nullptr };

        void PickSend(const std::wstring& value, bool fin, bool cancel)
        {
            if (!gp.send) return;
            JsonObject o;
            o.SetNamedValue(L"scope", JsonValue::CreateStringValue(L"pick"));
            o.SetNamedValue(L"box", JsonValue::CreateNumberValue(gp.box));
            o.SetNamedValue(L"key", JsonValue::CreateStringValue(gp.key));
            o.SetNamedValue(L"value", JsonValue::CreateStringValue(value));
            o.SetNamedValue(L"final", JsonValue::CreateBooleanValue(fin));
            o.SetNamedValue(L"cancel", JsonValue::CreateBooleanValue(cancel));
            double now = NowMs();
            if (fin)
            {
                g_pickWaiting = nullptr;
                if (g_pickTimer) g_pickTimer.Stop();
            }
            else if (now - g_pickAt < 50 && gp.window)
            {
                g_pickWaiting = o;
                if (!g_pickTimer)
                {
                    g_pickTimer = gp.window.DispatcherQueue().CreateTimer();
                    g_pickTimer.IsRepeating(false);
                    g_pickTimer.Interval(std::chrono::milliseconds(50));
                    g_pickTimer.Tick(Here([](auto&&, auto&&)
                        {
                            if (!g_pickWaiting || !gp.send || gp.done) return;
                            g_pickAt = NowMs();
                            gp.send(std::exchange(g_pickWaiting, nullptr));
                        }));
                }
                if (!g_pickTimer.IsRunning()) g_pickTimer.Start();
                return;
            }
            g_pickAt = now;
            gp.send(o);
        }
    }

    // A dialog's theme: Settings' own while it is open (its theme or color preset), else Windows'.
    mux::ElementTheme DialogTheme()
    {
        if (g.window)
            if (auto c = g.window.Content().try_as<mux::FrameworkElement>()) return c.ActualTheme();
        return mux::ElementTheme::Default;
    }

    void ShowColorPicker(JsonObject const& data, std::function<void(JsonObject)> send)
    {
        if (gp.window && !gp.done) { PickSend(gp.orig, true, true); gp.done = true; CloseWindow(gp.window); }
        gp = Picker{};
        gp.send = std::move(send);
        gp.box = data.GetNamedNumber(L"box", 0);
        gp.key = data.GetNamedString(L"key", L"").c_str();
        gp.orig = data.GetNamedString(L"current", L"").c_str();
        std::wstring start = gp.orig.empty() ? std::wstring(data.GetNamedString(L"auto", L"#808080").c_str()) : gp.orig;
        auto esc = [](winrt::hstring const& s) { return Esc(std::wstring(s.c_str())); };
        std::wstring x = LR"(<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">
<Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="*"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
<Grid x:Name="TitleBar" Height="40" Background="Transparent"><StackPanel Orientation="Horizontal" Spacing="12" Margin="16,0,0,0" VerticalAlignment="Center">
<Image Source="ms-appx:///deskboxes-small.png" Width="16" Height="16"/><TextBlock Text=")" + esc(data.GetNamedString(L"title", L"")) + LR"(" Style="{StaticResource CaptionTextBlockStyle}" VerticalAlignment="Center"/></StackPanel></Grid>
<ColorPicker x:Name="Picker" AutomationProperties.Name=")" + esc(data.GetNamedString(L"title", L"")) + LR"(" Grid.Row="1" Margin="24,4,24,12" HorizontalAlignment="Center" ColorSpectrumShape="Ring" IsAlphaEnabled="False" IsMoreButtonVisible="False" IsColorChannelTextInputVisible="False" IsHexInputVisible="True" IsColorPreviewVisible="True" Color=")" + Esc(start) + LR"("/>
<Grid Grid.Row="2" Padding="24,16" ColumnSpacing="8" Background="{ThemeResource LayerOnMicaBaseAltFillColorDefaultBrush}" BorderBrush="{ThemeResource CardStrokeColorDefaultBrush}" BorderThickness="0,1,0,0">
<Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions>
<Button x:Name="Ok" Style="{StaticResource AccentButtonStyle}" HorizontalAlignment="Stretch" Content=")" + esc(data.GetNamedString(L"ok", L"OK")) + LR"("/>
<Button x:Name="Cancel" Grid.Column="1" HorizontalAlignment="Stretch" Content=")" + esc(data.GetNamedString(L"cancel", L"Cancel")) + LR"("/>
</Grid></Grid>)";
        mux::FrameworkElement root{ nullptr };
        if (!Guarded(L"color picker XAML", [&] { root = LoadXaml(x); })) { PickSend(gp.orig, true, true); gp.done = true; return; }
        root.RequestedTheme(DialogTheme());
        gp.window = mux::Window();
        gp.window.SystemBackdrop(MakeBackdrop());
        gp.window.ExtendsContentIntoTitleBar(true);
        gp.window.Title(data.GetNamedString(L"title", L"Deskboxes"));
        gp.window.Content(root);
        gp.window.SetTitleBar(Find<mux::UIElement>(root, L"TitleBar"));
        auto aw = gp.window.AppWindow();
        HWND hwnd = winrt::Microsoft::UI::GetWindowFromWindowId(aw.Id());
        if (HICON ico = AppIcon())
            aw.SetIcon(winrt::Microsoft::UI::GetIconIdFromIcon(ico));
        if (auto op = aw.Presenter().try_as<winrt::Microsoft::UI::Windowing::OverlappedPresenter>())
        {
            op.IsResizable(false);
            op.IsMaximizable(false);
            op.IsMinimizable(false);
        }
        // Next to the pointer (where the menu was), kept on its monitor's work area.
        POINT pt{}; GetCursorPos(&pt);
        HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        MONITORINFO mi{ sizeof(mi) }; GetMonitorInfoW(mon, &mi);
        UINT dpi = GetDpiForWindow(hwnd); if (!dpi) dpi = 96;
        int w = MulDiv(380, dpi, 96), h = MulDiv(560, dpi, 96);
        auto& wa = mi.rcWork;
        // (A work area smaller than it: at its top left.)
        int left = std::max<int>(wa.left, std::min<int>(pt.x + 16, wa.right - w)), top = std::max<int>(wa.top, std::min<int>(pt.y - h / 3, wa.bottom - h));
        aw.MoveAndResize({ left, top, w, h });
        if (auto pk = Find<muxc::ColorPicker>(root, L"Picker"))
            pk.ColorChanged([](auto&&, muxc::ColorChangedEventArgs const& e) { if (!gp.done) PickSend(Hex(e.NewColor()), false, false); });
        if (auto b = Find<muxc::Button>(root, L"Ok"))
            b.Click(Here([weakRoot = winrt::weak_ref<mux::FrameworkElement>(root)](auto&&, auto&&)
            {
                auto root = weakRoot.get();
                auto pk = root ? Find<muxc::ColorPicker>(root, L"Picker") : muxc::ColorPicker{ nullptr };
                if (pk && !gp.done) PickSend(Hex(pk.Color()), true, false);
                gp.done = true;
                CloseSoon(gp.window);
            }));
        if (auto b = Find<muxc::Button>(root, L"Cancel"))
            b.Click(Here([](auto&&, auto&&)
            {
                if (!gp.done) PickSend(gp.orig, true, true);
                gp.done = true;
                CloseSoon(gp.window);
            }));
        root.KeyDown(Here([](auto&&, mux::Input::KeyRoutedEventArgs const& e)
        {
            if (e.Key() == winrt::Windows::System::VirtualKey::Escape)
            {
                if (!gp.done) PickSend(gp.orig, true, true);
                gp.done = true;
                CloseSoon(gp.window);
            }
        }));
        gp.window.Closed(Here([](auto const& sender, auto&&)
        {
            if (sender.template try_as<mux::Window>() != gp.window) return;
            if (!gp.done) PickSend(gp.orig, true, true);
            gp.done = true;
            if (g_pickTimer) g_pickTimer.Stop();
            g_pickTimer = nullptr;
            g_pickWaiting = nullptr;
            g_pickAt = -1e9;
            gp.window = nullptr;
            ScheduleRecycleAfterWindow();
        }));
        OpenDrawn(gp.window, hwnd);
        Log(L"color picker opened for %s (box %g)", gp.key.c_str(), gp.box);
    }

    namespace
    {
        struct Dialog
        {
            mux::Window window{ nullptr };
            std::function<void(JsonObject)> send;
            double id = 0;
            bool text = false;
            bool done = false;
        };
        Dialog gd;

        void DialogSend(bool ok, const std::wstring& value)
        {
            if (gd.done || !gd.send) return;
            gd.done = true;
            JsonObject o;
            o.SetNamedValue(L"scope", JsonValue::CreateStringValue(L"dialog"));
            o.SetNamedValue(L"dialog", JsonValue::CreateNumberValue(gd.id));
            o.SetNamedValue(L"ok", JsonValue::CreateBooleanValue(ok));
            o.SetNamedValue(L"value", JsonValue::CreateStringValue(value));
            gd.send(o);
        }

        std::wstring Trimmed(std::wstring s)
        {
            while (!s.empty() && iswspace(s.back())) s.pop_back();
            size_t a = 0;
            while (a < s.size() && iswspace(s[a])) ++a;
            return s.substr(a);
        }

        // OK (a name field must not be empty) or Cancel: answered, closed.
        void DialogEnd(mux::FrameworkElement const& root, bool ok)
        {
            std::wstring v;
            if (auto f = Find<muxc::TextBox>(root, L"Field")) v = Trimmed(f.Text().c_str());
            if (ok && gd.text && v.empty()) return;
            DialogSend(ok, v);
            CloseSoon(gd.window);
        }
    }

    void ShowDialog(JsonObject const& data, std::function<void(JsonObject)> send)
    {
        if (gd.window && !gd.done) { DialogSend(false, L""); CloseWindow(gd.window); }
        gd = Dialog{};
        gd.send = std::move(send);
        gd.id = data.GetNamedNumber(L"dialog", 0);
        gd.text = data.GetNamedString(L"kind", L"confirm") == L"text";
        auto s = [&](const wchar_t* k) { return Esc(std::wstring(data.GetNamedString(k, L"").c_str())); };
        std::wstring body = s(L"body");
        // (A line break in an attribute reads as a space unless written out.)
        for (size_t i = body.find(L'\n'); i != std::wstring::npos; i = body.find(L'\n', i)) body.replace(i, 1, L"&#10;");
        // A question of consent: two like buttons, and Enter is not a yes.
        bool even = data.GetNamedBoolean(L"even", false);
        // ContentDialog's look: the title (Subtitle), the text, the field; the buttons in a band
        // at the bottom.
        std::wstring x = LR"(<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" x:Name="Root">
<Grid.RowDefinitions><RowDefinition Height="*"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
<StackPanel x:Name="Content" Padding="24,24,24,24" Spacing="12">
<TextBlock Text=")" + s(L"title") + LR"(" Style="{StaticResource SubtitleTextBlockStyle}" TextWrapping="Wrap"/>)";
        if (!body.empty()) x += L"<TextBlock Text=\"" + body + L"\" TextWrapping=\"Wrap\"/>";
        if (gd.text) x += L"<TextBox x:Name=\"Field\" AutomationProperties.Name=\"" + s(L"title") + L"\" Text=\"" + s(L"value") + L"\" PlaceholderText=\"" + s(L"placeholder") + L"\" MaxLength=\"60\" Margin=\"0,4,0,0\"/>";
        x += LR"(</StackPanel>
<Grid x:Name="Band" Grid.Row="1" Padding="24" ColumnSpacing="8" Background="{ThemeResource LayerOnMicaBaseAltFillColorDefaultBrush}" BorderBrush="{ThemeResource CardStrokeColorDefaultBrush}" BorderThickness="0,1,0,0">
<Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions>)";
        // No cancel text: a message, with OK alone (on the right, as a ContentDialog's).
        if (s(L"cancel").empty())
            x += LR"(<Button x:Name="Ok" Grid.Column="1" Style="{StaticResource AccentButtonStyle}" HorizontalAlignment="Stretch" Content=")" + s(L"ok") + LR"("/>)";
        else
            x += std::wstring(L"<Button x:Name=\"Ok\" ") + (even ? L"" : L"Style=\"{StaticResource AccentButtonStyle}\" ") + LR"(HorizontalAlignment="Stretch" Content=")" + s(L"ok") + LR"("/>
<Button x:Name="Cancel" Grid.Column="1" HorizontalAlignment="Stretch" Content=")" + s(L"cancel") + LR"("/>)";
        x += LR"(</Grid></Grid>)";
        mux::FrameworkElement root{ nullptr };
        if (!Guarded(L"dialog XAML", [&] { root = LoadXaml(x); })) { DialogSend(false, L""); return; }
        root.RequestedTheme(DialogTheme());
        gd.window = mux::Window();
        gd.window.SystemBackdrop(MakeBackdrop());
        gd.window.Title(data.GetNamedString(L"title", L"Deskboxes"));
        gd.window.Content(root);
        auto aw = gd.window.AppWindow();
        HWND hwnd = winrt::Microsoft::UI::GetWindowFromWindowId(aw.Id());
        if (HICON ico = AppIcon())
            aw.SetIcon(winrt::Microsoft::UI::GetIconIdFromIcon(ico));
        if (auto op = aw.Presenter().try_as<winrt::Microsoft::UI::Windowing::OverlappedPresenter>())
        {
            op.IsResizable(false);
            op.IsMaximizable(false);
            op.IsMinimizable(false);
            op.IsAlwaysOnTop(true);
            // No title bar, as a ContentDialog (the border and rounded corners stay).
            op.SetBorderAndTitleBar(true, false);
        }
        // (Without a caption Windows leaves the corners square: rounded, as a dialog's.)
        DWM_WINDOW_CORNER_PREFERENCE corner = DWMWCP_ROUND;
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner, sizeof(corner));
        // Centered on the pointer's monitor (where the menu was), as wide as a ContentDialog.
        POINT pt{}; GetCursorPos(&pt);
        HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        MONITORINFO mi{ sizeof(mi) }; GetMonitorInfoW(mon, &mi);
        UINT dpi = GetDpiForWindow(hwnd); if (!dpi) dpi = 96;
        auto& wa = mi.rcWork;
        auto place = [hwnd, wa, dpi](double hDip)
        {
            int w = MulDiv(440, dpi, 96), h = (int)std::ceil(hDip * dpi / 96.0);
            if (auto win = gd.window) win.AppWindow().MoveAndResize({ wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2, w, h });
        };
        place(gd.text ? 216 : (body.empty() ? 160 : 196));
        // Handlers hold the root weakly: a strong capture in an element's own handler (or a
        // child's) is a cycle that would keep each closed dialog's tree alive.
        winrt::weak_ref<mux::FrameworkElement> weakRoot{ root };
        // Its real height once laid out (the text wraps).
        root.Loaded(Here([weakRoot, place, even](auto&&, auto&&)
        {
            auto root = weakRoot.get();
            if (!root) return;
            root.Measure({ 440, std::numeric_limits<float>::infinity() });
            double h = root.DesiredSize().Height;
            if (h > 60) place(h);
            if (auto f = Find<muxc::TextBox>(root, L"Field"))
            {
                f.Focus(mux::FocusState::Programmatic);
                f.SelectAll();
            }
            else if (auto b = Find<muxc::Button>(root, even ? L"Cancel" : L"Ok")) b.Focus(mux::FocusState::Programmatic);
        }));
        auto ok = Find<muxc::Button>(root, L"Ok");
        if (auto f = Find<muxc::TextBox>(root, L"Field"))
        {
            winrt::weak_ref<muxc::Button> weakOk{ ok };
            f.TextChanged(Here([weakOk](auto&& s, auto&&) { auto t = s.template as<muxc::TextBox>(); if (auto ok = weakOk.get(); ok && t) ok.IsEnabled(!Trimmed(t.Text().c_str()).empty()); }));
        }
        if (ok) ok.Click(Here([weakRoot](auto&&, auto&&) { if (auto root = weakRoot.get()) DialogEnd(root, true); }));
        if (auto b = Find<muxc::Button>(root, L"Cancel"))
            b.Click(Here([weakRoot](auto&&, auto&&) { if (auto root = weakRoot.get()) DialogEnd(root, false); }));
        root.KeyDown(Here([weakRoot, even](auto&&, mux::Input::KeyRoutedEventArgs const& e)
        {
            auto root = weakRoot.get();
            if (!root) return;
            if (e.Key() == winrt::Windows::System::VirtualKey::Escape) { e.Handled(true); DialogEnd(root, false); }
            else if (e.Key() == winrt::Windows::System::VirtualKey::Enter)
            {
                // (Enter on Cancel is Cancel's own click.)
                auto focused = mux::Input::FocusManager::GetFocusedElement(root.XamlRoot()).try_as<muxc::Button>();
                if (focused && focused.Name() == L"Cancel") return;
                // (Enter on Yes is Yes' own click; anywhere else it is no answer.)
                if (even) return;
                e.Handled(true);
                DialogEnd(root, true);
            }
        }));
        gd.window.Closed(Here([](auto const& sender, auto&&)
        {
            if (sender.template try_as<mux::Window>() != gd.window) return;
            DialogSend(false, L"");
            gd.window = nullptr;
            ScheduleRecycleAfterWindow();
        }));
        OpenDrawn(gd.window, hwnd);
        Log(L"dialog %g opened", gd.id);
    }

    void ShowSettings(JsonObject const& data, bool open, std::function<void(JsonObject)> send)
    {
        // A face asked for (box or widget settings, the gallery, setup) opens in a window of its own;
        // the rest in Settings. Each open window is brought up to the data.
        State* to = SettingsState();
        if (open)
        {
            std::wstring page = data.HasKey(L"page") && data.GetNamedValue(L"page").ValueType() == JsonValueType::String ? data.GetNamedString(L"page").c_str() : L"";
            bool box = data.HasKey(L"focusBox") && data.GetNamedValue(L"focusBox").ValueType() == JsonValueType::Number;
            auto wd = data.GetNamedObject(L"widgets", JsonObject());
            bool widget = wd.HasKey(L"focus") && wd.GetNamedValue(L"focus").ValueType() == JsonValueType::Number &&
                          !wd.GetNamedBoolean(L"focusSources", false) &&
                          !(wd.HasKey(L"eventDate") && wd.GetNamedValue(L"eventDate").ValueType() == JsonValueType::String);
            if (widget) to = FaceState(FaceKey(L"widgetsettings", (long long)wd.GetNamedNumber(L"focus")));
            else if (page == L"setup") to = FaceState(FaceKey(L"welcome", 0));
            else if (IsFace(page) || (page.empty() && box)) to = FaceState(FaceKey(page.empty() ? L"boxsettings" : page, box ? FocusTab(data) : 0));
        }
        // (By number: a window's data can close it.)
        for (size_t i = 0; i < g_states.size(); i++)
            if (State* s = g_states[i].get(); s != to && (s->window || s == SettingsState()))
            {
                UseState u(s);
                ShowIn(data, false, send);
            }
        UseState u(to);
        ShowIn(data, open, send);
    }

    void ShowIn(JsonObject const& data, bool open, std::function<void(JsonObject)> send)
    {
        double t0 = NowMs();
        // On its way out (see LeaveProc): closed now, before anything is read into it, and opened
        // anew if asked for.
        if (g.window && GetPropW(g.hwnd, kLeaving))
        {
            if (!open) return;
            // (Not drawn yet, so not seen either: it stays.)
            if (GetPropW(g.hwnd, kDrawing)) RemovePropW(g.hwnd, kLeaving);
            else CloseNow(g.window);
        }
        // Asked for while there is one already that nobody can see: a new one, which always comes to the front. (The
        // old one was brought up to the data, and it took a second click until a window showed.)
        std::wstring stay;
        if (open && g.window && !GetPropW(g.hwnd, kDrawing) && GetForegroundWindow() != g.hwnd && !InSight(g.hwnd))
        {
            DWORD cloaked = 0;
            DwmGetWindowAttribute(g.hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked));
            BYTE alpha = 255;
            GetLayeredWindowAttributes(g.hwnd, nullptr, &alpha, nullptr);
            Log(L"settings: the open window is not in sight (%s%s, cloaked %lu, alpha %u, %s); a new one instead", IsWindow(g.hwnd) ? L"" : L"gone, ",
                IsWindowVisible(g.hwnd) ? L"visible" : L"hidden", cloaked, alpha, IsIconic(g.hwnd) ? L"minimized" : L"under others");
            if (!IsFace(g.page)) stay = g.page;
            CloseNow(g.window);
        }
        // A refresh leaves out the fixed texts (strings, color and category names, known folders):
        // the ones had so far stay. A new table (an open, another language) is read anew.
        bool newStrings = data.HasKey(L"strings");
        if (g.data)
        {
            for (auto key : { L"strings", L"colors", L"categories" })
                if (!data.HasKey(key) && g.data.HasKey(key)) data.SetNamedValue(key, g.data.GetNamedValue(key));
            auto fb = data.GetNamedObject(L"folderBoxes", JsonObject());
            auto oldFb = g.data.GetNamedObject(L"folderBoxes", JsonObject());
            if (data.HasKey(L"folderBoxes") && !fb.HasKey(L"known") && oldFb.HasKey(L"known")) fb.SetNamedValue(L"known", oldFb.GetNamedValue(L"known"));
        }
        if (newStrings || !g.data) { g.strsOk = false; g.index.clear(); g.hits.clear(); }
        g.data = data;
        g.send = std::move(send);
        if (!g.window && !open) return;
        // Only the download went on: move the progress bar instead of building the page again
        // (a rebuild per percent would restart the ring and flicker).
        {
            // Most fields (including the language table) can be shared. The transport
            // request ID changes on every refresh and is unrelated to the visible page.
            JsonObject copy, update, status;
            // (Nor the fixed texts: another language changes the app's settings too.)
            for (auto const& field : data)
                if (field.Key() != L"id" && field.Key() != L"update" && field.Key() != L"strings" && field.Key() != L"colors" && field.Key() != L"categories")
                    copy.Insert(field.Key(), field.Value());
            auto original = data.GetNamedObject(L"update", JsonObject());
            for (auto const& field : original)
                if (field.Key() != L"status") update.Insert(field.Key(), field.Value());
            auto st = original.GetNamedObject(L"status", JsonObject());
            double progress = st.GetNamedNumber(L"progress", 0);
            for (auto const& field : st)
                if (field.Key() != L"progress") status.Insert(field.Key(), field.Value());
            update.SetNamedValue(L"status", status);
            copy.SetNamedValue(L"update", update);
            std::wstring sig = copy.Stringify().c_str();
            bool same = !open && g.window && sig == g.lastSig;
            if (!same && !open && g.window && Timing())
            {
                auto redact = [](std::wstring s)
                {
                    const std::wstring needle = L"\"key\":\"";
                    for (size_t i = s.find(needle); i != std::wstring::npos; i = s.find(needle, i + needle.size()))
                    {
                        size_t val = i + needle.size(), end = val;
                        while (end < s.size() && s[end] != L'"') { if (s[end] == L'\\' && end + 1 < s.size()) ++end; ++end; }
                        s.replace(val, end - val, L"***");
                    }
                    return s;
                };
                std::wstring was = redact(g.lastSig), now = redact(sig);
                size_t at = 0;
                while (at < now.size() && at < was.size() && now[at] == was[at]) ++at;
                size_t from = at > 60 ? at - 60 : 0;
                Log(L"settings: refresh differs at %zu: was \"%.140s\" now \"%.140s\"", at, was.substr(std::min(from, was.size())).c_str(), now.substr(std::min(from, now.size())).c_str());
            }
            // Conditional controls and widget names can change without a language change.
            if (!same) g.index.clear();
            g.lastSig = sig;
            if (same)
            {
                auto root = g.window.Content().try_as<mux::FrameworkElement>();
                // A page put in by a page switch is a XAML document of its own (its own names).
                if (auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr })
                    if (auto pg = nav.Content().try_as<mux::FrameworkElement>(); pg && Find<muxc::ProgressBar>(pg, L"UpdBar")) root = pg;
                if (root)
                {
                    double pct = std::round(progress * 100.0);
                    if (auto bar = Find<muxc::ProgressBar>(root, L"UpdBar"))
                    {
                        bar.IsIndeterminate(pct <= 0);
                        bar.Value(pct);
                    }
                    if (auto t = Find<muxc::TextBlock>(root, L"UpdPct")) t.Text(Num(pct) + L"%");
                }
                return;
            }
        }
        bool fresh = !g.window;
        if (fresh) MakeWindow();
        if (open)
        {
            if (fresh || IsFace(g.page)) g.page = stay.empty() ? L"home" : stay;
            // Opened for a page (Sorting rules...), a face (box or widget settings, the gallery, setup)
            // or a box.
            bool boxFace = false;
            if (data.HasKey(L"page") && data.GetNamedValue(L"page").ValueType() == JsonValueType::String)
            {
                std::wstring to = data.GetNamedString(L"page").c_str();
                if (to == L"setup") to = L"welcome";
                if (to == L"welcome") g.setup = {};
                if (to == L"searchlook") g.focusExp = L"SearchAppearanceHead";
                to = CanonPage(to);
                boxFace = to == L"boxsettings";
                if (!fresh && !IsFace(to)) NoteVisit(to);
                g.page = to;
            }
            if (boxFace)
            {
                if (data.HasKey(L"focusBox") && data.GetNamedValue(L"focusBox").ValueType() == JsonValueType::Number)
                    g.faceBox = (long long)data.GetNamedNumber(L"focusBox"), g.faceTab = FocusTab(data);
                if (!FaceBoxData()) g.page = L"home";
            }
            else if (data.HasKey(L"focusBox") && data.GetNamedValue(L"focusBox").ValueType() == JsonValueType::Number)
            {
                // (A box's settings are its own window face now.)
                g.faceBox = (long long)data.GetNamedNumber(L"focusBox"), g.faceTab = FocusTab(data);
                g.page = FaceBoxData() ? L"boxsettings" : L"boxes";
            }
            // A widget opens its editor. Events and data sources are shared on Widgets.
            auto wd = data.GetNamedObject(L"widgets", JsonObject());
            if (wd.HasKey(L"focus") && wd.GetNamedValue(L"focus").ValueType() == JsonValueType::Number)
            {
                g.faceWidget = (long long)wd.GetNamedNumber(L"focus");
                g.page = L"widgetsettings";
            }
            if (wd.HasKey(L"eventDate") && wd.GetNamedValue(L"eventDate").ValueType() == JsonValueType::String)
            {
                g.eventDate = wd.GetNamedString(L"eventDate").c_str();
                g.focusExp = L"CalAdd";
                g.page = L"widgets";
            }
            // A stocks widget waiting for its source or key: the data sources.
            if (wd.GetNamedBoolean(L"focusSources", false))
            {
                g.focusExp = L"SrcHead";
                g.page = L"widgets";
            }
        }
        if (g.page == L"widgetsettings" && !FaceWidgetData())
        {
            CloseWindow(g.window);
            return;
        }
        // The face window with nothing to show as a face (its box gone): closed.
        if (g_cur != SettingsState() && !IsFace(g.page))
        {
            CloseWindow(g.window);
            return;
        }
        // Its tab was taken out of the group, or put in another: that box's controls from now on.
        if (g.page == L"boxsettings")
            if (auto b = FaceBoxData())
                if (long long id = (long long)b.GetNamedNumber(L"id", 0); id != g.faceBox)
                {
                    g.faceBox = id;
                    g.builtPage.clear();
                }
        // A box gone while its settings show (removed there, or on the desktop): nothing left to set.
        if (!open && g.page == L"boxsettings" && !FaceBoxData())
        {
            // (Settings' own window stays, on Home.)
            if (g_cur != SettingsState())
            {
                CloseWindow(g.window);
                return;
            }
            g.page = L"home";
        }
        auto title = g.data.GetNamedObject(L"strings", JsonObject()).GetNamedString(L"title", L"Deskboxes");
        g.window.Title(IsFace(g.page) ? winrt::hstring(Unesc(FaceTitle(CurrentPage()))) : title);
        // A page is on its way in: brought up to this data once it is there (a whole new window's
        // content now was replaced by that page, made from the data before).
        if (!fresh && !open && g.switchTimer && g.switchTimer.IsRunning()) { g.changedMeanwhile = true; return; }
        // Already showing this page in this language: updated where it is (see Refresh).
        // (The window's own look too: theme, backdrop and accent put in where they are.)
        if (!fresh && !open && g.page == g.builtPage &&
            (!newStrings || g.stringsSig == std::wstring(g.data.GetNamedObject(L"strings", JsonObject()).Stringify().c_str())) &&
            (g_lookSig == WindowLookSig() ? Refresh() : RestyleInPlace()))
            return;
        Build();
        if (fresh && !g.window.Content())
        {
            // The page could not be made (logged): Home, rather than an empty window.
            Log(L"settings: page %s could not be shown; Home instead", g.page.c_str());
            g.page = L"home";
            g.focusExp.clear();
            Build();
            if (!g.window.Content()) { CloseNow(g.window); return; }
        }
        if (open)
        {
            FitFace(fresh);
            OpenDrawn(g.window, g.hwnd);
            if (IsIconic(g.hwnd)) ShowWindow(g.hwnd, SW_RESTORE);
            TimeOpen(t0);
            static bool toured = false;
            if (fresh && !toured && !ShotsDir().empty())
            {
                toured = true;
                Log(L"settings tour: opened on %s", g.page.c_str());
                TourNext(0);
            }
            if (fresh) DragTest();
        }
        Log(L"settings %s (%u boxes) in %.0f ms", fresh ? L"opened" : L"refreshed", g.data.GetNamedArray(L"boxes", JsonArray()).Size(), NowMs() - t0);
    }

    void UndoReady()
    {
        if (!g_undoKey || !g_undoIn) return;
        UseState u(g_undoIn);
        ShowUndoBar(std::exchange(g_undoKey, nullptr));
    }

    void ShowPlaces(JsonObject const& data)
    {
        double id = data.GetNamedNumber(L"box", 0);
        auto in = std::find_if(g_states.begin(), g_states.end(), [&](auto const& s) { return s->window && s->page == L"widgetsettings" && (double)s->faceWidget == id; });
        if (in == g_states.end()) return;
        UseState u(in->get());
        // (An answer to words typed before the last ones: the next answer is the one to show.)
        if (id != g.placeFor || std::wstring(data.GetNamedString(L"query", L"").c_str()) != g.placeText) return;
        auto root = g.window.Content().try_as<mux::FrameworkElement>();
        auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr };
        auto page = nav ? nav.Content().try_as<mux::FrameworkElement>() : mux::FrameworkElement{ nullptr };
        auto box = page ? Find<muxc::AutoSuggestBox>(page, L"W" + std::to_wstring((long long)id) + L"Place") : muxc::AutoSuggestBox{ nullptr };
        if (!box) return;
        g.placeList.clear();
        auto items = winrt::single_threaded_vector<winrt::Windows::Foundation::IInspectable>();
        for (auto const& v : data.GetNamedArray(L"list", JsonArray()))
        {
            auto o = v.GetObject();
            std::wstring name = o.GetNamedString(L"name", L"").c_str(), area = o.GetNamedString(L"area", L"").c_str();
            g.placeList.push_back(area.empty() ? name : name + L", " + area);
            items.Append(winrt::box_value(winrt::hstring(g.placeList.back())));
        }
        if (g.placeList.empty()) items.Append(winrt::box_value(winrt::hstring(Unesc(Str(L"wPlaceNone")))));
        box.ItemsSource(items);
        box.IsSuggestionListOpen(true);
    }

    bool HostWindowsOpen()
    {
        return gp.window || gd.window || std::any_of(g_states.begin(), g_states.end(), [](auto const& s) { return s->window != nullptr; });
    }
}
