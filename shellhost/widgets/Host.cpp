// The widget host (`--widgets --pipe NAME`): what is on the widgets' cards, drawn with WinUI on a
// layer over the core's surface on each screen (docs/ARCHITECTURE.md §18).
//
// The core says which widgets are live, where they are and what lies over them; only there does the
// layer's window exist (its region), so everywhere else the pointer reaches the core's surface. A
// widget that is not live is drawn by the core from the last picture made of it here. What a widget
// does not take of the pointer (its background: a drag, a right-click, the wheel) goes to the core's
// surface as the window messages it would have had.
#include "pch.h"
#include "View.h"
#include "../AccentKeys.h"
#include "../Log.h"
#include "../Pipe.h"
#include <DispatcherQueue.h>
#include <fstream>
#include <robuffer.h>
#include <windowsx.h>
#include <windows.ui.composition.interop.h>
#include <winrt/Microsoft.UI.Content.h>
#include <winrt/Windows.Security.Cryptography.h>
#include <winrt/Windows.Storage.Streams.h>
#include <winrt/Windows.UI.Composition.h>

using namespace winrt;
using namespace winrt::Windows::Data::Json;
namespace mux = winrt::Microsoft::UI::Xaml;
namespace muxc = winrt::Microsoft::UI::Xaml::Controls;
namespace muxi = winrt::Microsoft::UI::Xaml::Input;
namespace input = winrt::Microsoft::UI::Input;
using winrt::Microsoft::UI::Dispatching::DispatcherQueue;
using winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer;
using winrt::Windows::UI::Color;

namespace dbx::widgets
{
    std::wstring Model::Opt(const wchar_t* key) const { return Str(opts, key); }

    static JsonObject g_texts;
    std::wstring Text(const wchar_t* key) { return Str(g_texts, key); }

    std::unique_ptr<View> MakeView(std::wstring const& kind, Ctx ctx)
    {
        if (kind == L"bluetooth") return MakeBluetooth(std::move(ctx));
        if (kind == L"sample") return MakeSample(std::move(ctx));
        return nullptr;
    }

    namespace
    {
        // How long after a change the core's picture is made again, ms.
        constexpr int kPictureMs = 250;
        // And once more when what moves in a widget (a switch, a row going up) has settled, ms.
        constexpr int kSettledMs = 900;
        // How far in from a widget's edge the pointer takes the edge, DIPs (`EDGE_IN` in resize.rs).
        constexpr double kEdge = 6;
        // Memory not in use is given back this long after the last thing happened, s.
        constexpr int kTrimS = 10;

        Pipe g_pipe;
        DispatcherQueue g_ui{ nullptr };
        HWND g_core = nullptr;     // the core's window (its process may take the foreground)
        bool g_ending = false;

        // A background that lets the desktop through.
        struct Clear : mux::Media::SystemBackdropT<Clear>
        {
            using Target = winrt::Microsoft::UI::Composition::ICompositionSupportsSystemBackdrop;
            static winrt::Windows::UI::Composition::Compositor Comp()
            {
                static winrt::Windows::System::DispatcherQueueController queue{ nullptr };
                static winrt::Windows::UI::Composition::Compositor c{ nullptr };
                if (!c)
                {
                    DispatcherQueueOptions o{ sizeof(o), DQTYPE_THREAD_CURRENT, DQTAT_COM_NONE };
                    CreateDispatcherQueueController(o, reinterpret_cast<ABI::Windows::System::IDispatcherQueueController**>(put_abi(queue)));
                    c = winrt::Windows::UI::Composition::Compositor();
                }
                return c;
            }
            void OnTargetConnected(Target const& t, mux::XamlRoot const&)
            {
                Guarded(L"clear background", [&] { t.SystemBackdrop(Comp().CreateColorBrush({ 0, 0, 0, 0 })); });
            }
            void OnTargetDisconnected(Target const& t) { t.SystemBackdrop(nullptr); }
        };

        // (A class of its own only because an element's cursor is its own to set.)
        struct CellGrid : muxc::GridT<CellGrid>
        {
            input::InputSystemCursorShape shape = input::InputSystemCursorShape::Arrow;
            void Cursor(input::InputSystemCursorShape s)
            {
                if (s == shape) return;
                shape = s;
                ProtectedCursor(input::InputSystemCursor::Create(s));
            }
        };

        struct Layer
        {
            HWND parent = nullptr, surface = nullptr, window = nullptr;
            int x = 0, y = 0, w = 0, h = 0;      // pixels in the parent
            double scale = 1;
            mux::Hosting::DesktopWindowXamlSource source{ nullptr };
            muxc::Canvas canvas{ nullptr };
        };

        struct Cell
        {
            Model m;
            std::unique_ptr<View> view;
            com_ptr<CellGrid> grid;
            muxc::ContentPresenter host{ nullptr };
            std::map<std::wstring, mux::Media::SolidColorBrush> brushes;   // by what each is for
            int screen = -1;           // the layer it is in
            bool live = false;
            bool pressed = false;      // the core has the left button: it went down on its background
            bool control = false;      // it went down on something of the widget's own (a button, a text)
            bool held = false;         // and on what can be dragged by: from `from` (its surface's pixels)
            POINT from{}, at{};        // `at`: where the pointer was last
            DispatcherQueueTimer again{ nullptr }, settled{ nullptr };
            bool drawing = false, stale = false;
            uint64_t seen = 0;         // the last picture sent (a hash)
        };

        std::map<int, Layer> g_layers;
        std::map<long long, std::shared_ptr<Cell>> g_cells;
        long long g_hover = 0;
        DWORD g_downAt = 0;
        POINT g_downPt{};
        long long g_downId = 0;
        DispatcherQueueTimer g_trim{ nullptr };

        // Something happened: the memory it took is given back once it is quiet.
        void Active()
        {
            if (!g_trim)
            {
                g_trim = g_ui.CreateTimer();
                g_trim.IsRepeating(false);
                g_trim.Interval(std::chrono::seconds(kTrimS));
                g_trim.Tick([](auto&&, auto&&) { SetProcessWorkingSetSize(GetCurrentProcess(), (SIZE_T)-1, (SIZE_T)-1); });
            }
            g_trim.Stop();
            g_trim.Start();
        }

        Color ToColor(std::wstring const& s, Color fallback)
        {
            // "#AARRGGBB"
            if (s.size() != 9 || s[0] != L'#') return fallback;
            wchar_t* end = nullptr;
            unsigned long v = wcstoul(s.c_str() + 1, &end, 16);
            return *end ? fallback : Color{ (uint8_t)(v >> 24), (uint8_t)(v >> 16), (uint8_t)(v >> 8), (uint8_t)v };
        }

        Color Faded(Color c, double a) { c.A = (uint8_t)std::lround(c.A * a); return c; }

        LRESULT CALLBACK LayerProc(HWND h, UINT m, WPARAM w, LPARAM l)
        {
            // (A press on the desktop does not bring Explorer's window to the front by itself.)
            if (m == WM_ERASEBKGND) return 1;
            return DefWindowProcW(h, m, w, l);
        }

        // ------------------------------------------------------------ pictures

        uint64_t Hash(uint8_t const* p, size_t n)
        {
            uint64_t h = 1469598103934665603ull;
            size_t i = 0;
            for (; i + 8 <= n; i += 8) { uint64_t v; memcpy(&v, p + i, 8); h = (h ^ v) * 1099511628211ull; h ^= h >> 29; }
            for (; i < n; ++i) h = (h ^ p[i]) * 1099511628211ull;
            return h;
        }

        // The widget's contents as they are now, for the core to draw while the widget is not live.
        winrt::fire_and_forget SendPicture(std::shared_ptr<Cell> c)
        {
            if (c->drawing) { c->stale = true; co_return; }
            c->drawing = true;
            c->stale = false;
            try
            {
                mux::Media::Imaging::RenderTargetBitmap b;
                co_await b.RenderAsync(c->host);
                int w = b.PixelWidth(), h = b.PixelHeight();
                if (w > 0 && h > 0 && !g_ending)
                {
                    auto px = co_await b.GetPixelsAsync();
                    uint8_t* data = nullptr;
                    check_hresult(px.as<::Windows::Storage::Streams::IBufferByteAccess>()->Buffer(&data));
                    uint64_t now = Hash(data, px.Length()) ^ (uint64_t)w << 32 ^ (uint64_t)h;
                    if (now != c->seen && !g_ending)
                    {
                        c->seen = now;
                        auto o = Msg(L"picture", (double)c->m.id);
                        o.SetNamedValue(L"w", JsonValue::CreateNumberValue(w));
                        o.SetNamedValue(L"h", JsonValue::CreateNumberValue(h));
                        o.SetNamedValue(L"size", JsonValue::CreateStringValue(c->m.size));
                        o.SetNamedValue(L"px", JsonValue::CreateStringValue(winrt::Windows::Security::Cryptography::CryptographicBuffer::EncodeToBase64String(px)));
                        g_pipe.Write(o);
                    }
                }
            }
            catch (hresult_error const& e) { Log(L"widget %lld: no picture: 0x%08X %s", c->m.id, (unsigned)e.code().value, e.message().c_str()); }
            c->drawing = false;
            if (c->stale && !g_ending) SendPicture(c);
        }

        void PictureSoon(std::shared_ptr<Cell> const& c)
        {
            Active();
            if (!c->again)
                for (auto [t, ms] : { std::pair(&c->again, kPictureMs), std::pair(&c->settled, kSettledMs) })
                {
                    *t = g_ui.CreateTimer();
                    t->IsRepeating(false);
                    t->Interval(std::chrono::milliseconds(ms));
                    t->Tick([w = std::weak_ptr(c)](auto&&, auto&&) { if (auto c = w.lock()) SendPicture(c); });
                }
            c->settled.Stop();
            c->settled.Start();
            // (Not put off: what changes all the time has its picture made four times a second.)
            if (!c->again.IsRunning()) c->again.Start();
        }

        // ------------------------------------------------------------ the pointer

        // Where the pointer is, in the core's surface. (Not the cursor's place: a finger has none.)
        void Follow(Cell& c, muxi::PointerRoutedEventArgs const& e)
        {
            auto it = g_layers.find(c.screen);
            if (it == g_layers.end()) return;
            auto p = e.GetCurrentPoint(it->second.canvas).Position();
            c.at = { std::lround(p.X * it->second.scale), std::lround(p.Y * it->second.scale) };
        }

        // To the core's surface, as the message it would have had there.
        void Post(Cell const& c, UINT m, WPARAM w)
        {
            auto it = g_layers.find(c.screen);
            if (it == g_layers.end()) return;
            POINT p = c.at;
            // (The wheel's place is on the screen, a button's in the window.)
            if (m == WM_MOUSEWHEEL) ClientToScreen(it->second.surface, &p);
            PostMessageW(it->second.surface, m, w, MAKELPARAM((short)p.x, (short)p.y));
        }

        void Hover(long long id)
        {
            if (g_hover == id) return;
            g_hover = id;
            g_pipe.Write(Msg(L"hover", (double)id));
        }

        // What is under the pointer takes a drag for itself (text, a slider, a switch), or not (a button:
        // the widget can be dragged by it).
        bool DragsItself(mux::DependencyObject at, mux::DependencyObject const& top)
        {
            for (; at && at != top; at = mux::Media::VisualTreeHelper::GetParent(at))
                if (at.try_as<muxc::TextBox>() || at.try_as<muxc::RichEditBox>() || at.try_as<muxc::PasswordBox>() || at.try_as<muxc::Slider>() || at.try_as<muxc::ToggleSwitch>() ||
                    at.try_as<muxc::Primitives::ScrollBar>() || at.try_as<muxc::Primitives::Thumb>())
                    return true;
            return false;
        }

        // The keyboard goes back to the desktop after a click, unless something is being typed or
        // chosen: typing anywhere searches, Ctrl+Z undoes.
        void KeyboardBack(std::shared_ptr<Cell> const& c)
        {
            auto it = g_layers.find(c->screen);
            auto root = c->grid.as<mux::UIElement>().XamlRoot();
            if (it == g_layers.end() || !root) return;
            auto now = muxi::FocusManager::GetFocusedElement(root).try_as<mux::DependencyObject>();
            if (now && (now.try_as<muxc::TextBox>() || now.try_as<muxc::RichEditBox>() || now.try_as<muxc::PasswordBox>())) return;
            for (auto const& p : mux::Media::VisualTreeHelper::GetOpenPopupsForXamlRoot(root))
                if (!p.Child().try_as<muxc::ToolTip>()) return;
            SetFocus(it->second.surface);
        }

        // The left button on a widget's background, from when it goes down until it is let go. The
        // core drags the widget; what it draws then is asked for now, before it moves.
        void WirePointer(std::shared_ptr<Cell> const& c)
        {
            std::weak_ptr<Cell> weak = c;
            mux::UIElement g = c->grid.as<mux::UIElement>();
            g.PointerPressed([weak](auto&& s, muxi::PointerRoutedEventArgs const& e)
            {
                auto c = weak.lock();
                if (!c || !c->live) return;
                Follow(*c, e);
                auto p = e.GetCurrentPoint(nullptr).Properties();
                // The core gets the foreground, for the menu host or its own window.
                DWORD pid = 0;
                GetWindowThreadProcessId(g_core, &pid);
                AllowSetForegroundWindow(pid);
                Active();
                if (p.IsRightButtonPressed()) Post(*c, WM_RBUTTONDOWN, MK_RBUTTON);
                else if (p.IsLeftButtonPressed())
                {
                    POINT at = c->at;
                    DWORD now = GetTickCount();
                    bool twice = g_downId == c->m.id && now - g_downAt <= GetDoubleClickTime() && abs(at.x - g_downPt.x) <= GetSystemMetrics(SM_CXDOUBLECLK) / 2 && abs(at.y - g_downPt.y) <= GetSystemMetrics(SM_CYDOUBLECLK) / 2;
                    g_downAt = twice ? 0 : now; g_downPt = at; g_downId = c->m.id;
                    c->pressed = true;
                    s.template as<mux::UIElement>().CapturePointer(e.Pointer());
                    SendPicture(c);
                    Post(*c, twice ? WM_LBUTTONDBLCLK : WM_LBUTTONDOWN, MK_LBUTTON);
                }
                else return;
                e.Handled(true);
            });
            g.PointerMoved([weak](auto&&, muxi::PointerRoutedEventArgs const& e)
            {
                auto c = weak.lock();
                if (!c) return;
                Follow(*c, e);
                if (c->pressed) { Post(*c, WM_MOUSEMOVE, MK_LBUTTON); return; }
                // The edges resize it: the cursor says so.
                using Shape = input::InputSystemCursorShape;
                auto p = e.GetCurrentPoint(c->grid.as<mux::UIElement>()).Position();
                Shape shape = Shape::Arrow;
                if (c->m.edges)
                {
                    bool l = p.X < kEdge, t = p.Y < kEdge, r = p.X > c->m.w - kEdge, b = p.Y > c->m.h - kEdge;
                    shape = (l && t) || (r && b) ? Shape::SizeNorthwestSoutheast : (r && t) || (l && b) ? Shape::SizeNortheastSouthwest : l || r ? Shape::SizeWestEast : t || b ? Shape::SizeNorthSouth : Shape::Arrow;
                }
                c->grid->Cursor(shape);
            });
            g.PointerReleased([weak](auto&& s, muxi::PointerRoutedEventArgs const& e)
            {
                auto c = weak.lock();
                if (!c) return;
                Follow(*c, e);
                auto kind = e.GetCurrentPoint(nullptr).Properties().PointerUpdateKind();
                if (kind == input::PointerUpdateKind::RightButtonReleased) { Post(*c, WM_RBUTTONUP, 0); e.Handled(true); return; }
                if (!c->pressed || kind != input::PointerUpdateKind::LeftButtonReleased) return;
                c->pressed = false;
                Post(*c, WM_LBUTTONUP, 0);
                s.template as<mux::UIElement>().ReleasePointerCapture(e.Pointer());
                e.Handled(true);
            });
            // Held by a button and moved: the widget goes along, as by its background, and nothing is
            // clicked.
            g.AddHandler(mux::UIElement::PointerPressedEvent(), box_value(muxi::PointerEventHandler([weak](auto&&, muxi::PointerRoutedEventArgs const& e)
            {
                auto c = weak.lock();
                if (!c || !c->live || c->pressed) return;
                c->control = e.GetCurrentPoint(nullptr).Properties().IsLeftButtonPressed();
                c->held = c->control && !DragsItself(e.OriginalSource().try_as<mux::DependencyObject>(), c->grid.as<mux::DependencyObject>());
                if (!c->held) return;
                Follow(*c, e);
                c->from = c->at;
                SendPicture(c);
            })), true);
            g.AddHandler(mux::UIElement::PointerMovedEvent(), box_value(muxi::PointerEventHandler([weak](auto&& s, muxi::PointerRoutedEventArgs const& e)
            {
                auto c = weak.lock();
                if (!c || !c->held || c->pressed) return;
                if (!e.GetCurrentPoint(nullptr).Properties().IsLeftButtonPressed()) { c->held = false; return; }
                auto it = g_layers.find(c->screen);
                Follow(*c, e);
                POINT p = c->at;
                // (As far as the core has it: `widget_move`.)
                double slack = 4 * (it == g_layers.end() ? 1 : it->second.scale);
                if (std::max(abs(p.x - c->from.x), abs(p.y - c->from.y)) <= slack) return;
                c->held = c->control = false;
                for (auto at = e.OriginalSource().try_as<mux::DependencyObject>(); at && at != s.template try_as<mux::DependencyObject>(); at = mux::Media::VisualTreeHelper::GetParent(at))
                    if (auto u = at.try_as<mux::UIElement>()) u.ReleasePointerCaptures();
                if (!s.template as<mux::UIElement>().CapturePointer(e.Pointer()) || it == g_layers.end()) return;
                c->pressed = true;
                PostMessageW(it->second.surface, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM((short)c->from.x, (short)c->from.y));
                Post(*c, WM_MOUSEMOVE, MK_LBUTTON);
            })), true);
            g.AddHandler(mux::UIElement::PointerReleasedEvent(), box_value(muxi::PointerEventHandler([weak](auto&&, auto&&)
            {
                auto c = weak.lock();
                if (!c) return;
                c->held = false;
                // (Not after a right-click, or it would close the menu. After the control is done with it.)
                if (!std::exchange(c->control, false)) return;
                g_ui.TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [c] { Guarded(L"the keyboard back", [&] { KeyboardBack(c); }); });
            })), true);
            // (The core's window took the pointer: it has the rest of the drag from Windows. With the
            // button up by now, it may not have heard of that.)
            g.PointerCaptureLost([weak](auto&&, auto&&)
            {
                auto c = weak.lock();
                if (!c || !std::exchange(c->pressed, false)) return;
                if (!(GetAsyncKeyState(GetSystemMetrics(SM_SWAPBUTTON) ? VK_RBUTTON : VK_LBUTTON) & 0x8000)) Post(*c, WM_LBUTTONUP, 0);
            });
            g.PointerWheelChanged([weak](auto&&, muxi::PointerRoutedEventArgs const& e)
            {
                auto c = weak.lock();
                if (!c) return;
                Follow(*c, e);
                auto p = e.GetCurrentPoint(nullptr).Properties();
                if (p.IsHorizontalMouseWheel()) return;
                Post(*c, WM_MOUSEWHEEL, MAKEWPARAM(0, (short)p.MouseWheelDelta()));
                e.Handled(true);
            });
            // A finger held on it is a right-click.
            g.RightTapped([weak](auto&&, muxi::RightTappedRoutedEventArgs const& e)
            {
                auto c = weak.lock();
                if (!c || !c->live || e.PointerDeviceType() == input::PointerDeviceType::Mouse) return;
                Post(*c, WM_RBUTTONDOWN, MK_RBUTTON);
                Post(*c, WM_RBUTTONUP, 0);
                e.Handled(true);
            });
            g.PointerEntered([weak](auto&&, auto&&) { if (auto c = weak.lock(); c && c->live) Hover(c->m.id); });
            g.PointerExited([weak](auto&&, auto&&) { if (auto c = weak.lock(); c && g_hover == c->m.id) Hover(0); });
            // Files dragged over it: the core's surface takes them (its layer goes out of the way).
            g.AllowDrop(true);
            g.DragEnter([weak](auto&&, mux::DragEventArgs const& e)
            {
                e.AcceptedOperation(winrt::Windows::ApplicationModel::DataTransfer::DataPackageOperation::None);
                if (weak.lock()) g_pipe.Write(Msg(L"files"));
            });
            // Whatever a control did with the pointer or the keyboard, it may look different now.
            auto touched = [weak] { if (auto c = weak.lock()) PictureSoon(c); };
            g.AddHandler(mux::UIElement::PointerReleasedEvent(), box_value(muxi::PointerEventHandler([touched](auto&&, auto&&) { touched(); })), true);
            g.AddHandler(mux::UIElement::PointerExitedEvent(), box_value(muxi::PointerEventHandler([touched](auto&&, auto&&) { touched(); })), true);
            g.AddHandler(mux::UIElement::PointerWheelChangedEvent(), box_value(muxi::PointerEventHandler([touched](auto&&, auto&&) { touched(); })), true);
            g.AddHandler(mux::UIElement::KeyUpEvent(), box_value(muxi::KeyEventHandler([touched](auto&&, auto&&) { touched(); })), true);
            g.LostFocus([touched](auto&&, auto&&) { touched(); });
        }

        // ------------------------------------------------------------ widgets

        // The colors the core worked out, under the names WinUI's controls look for.
        void ApplyLook(Cell& c)
        {
            auto const& k = c.m.look;
            std::map<std::wstring, Color> want = {
                { L"TextFillColorPrimaryBrush", k.fg },
                { L"TextFillColorSecondaryBrush", k.fg2 },
                { L"TextFillColorTertiaryBrush", k.fg3 },
                { L"DividerStrokeColorDefaultBrush", k.line },
                { L"AccentFillColorDefaultBrush", k.accent },
                { L"AccentFillColorSecondaryBrush", Faded(k.accent, 0.9) },
                { L"AccentFillColorTertiaryBrush", Faded(k.accent, 0.8) },
                { L"AccentAAFillColorDefaultBrush", k.accent },
                { L"AccentFillColorSelectedTextBackgroundBrush", k.accent },
                { L"AccentTextFillColorPrimaryBrush", k.accent },
                { L"AccentTextFillColorSecondaryBrush", k.accent },
                { L"AccentTextFillColorTertiaryBrush", Faded(k.accent, 0.8) },
                { L"TextOnAccentFillColorPrimaryBrush", k.onAccent },
                { L"TextOnAccentFillColorSecondaryBrush", Faded(k.onAccent, 0.7) },
                // (WinUI's own of its light and dark theme: here for `Ctx::brush`.)
                { L"ControlFillColorDefaultBrush", k.light ? Color{ 0xB3, 255, 255, 255 } : Color{ 0x0F, 255, 255, 255 } },
                { L"SystemFillColorCriticalBrush", k.light ? Color{ 255, 0xC4, 0x2B, 0x1C } : Color{ 255, 0xFF, 0x99, 0xA4 } },
            };
            bool first = c.brushes.empty();
            for (auto const& [name, color] : want)
            {
                auto& b = c.brushes[name];
                if (!b) b = mux::Media::SolidColorBrush(color);
                else if (b.Color() != color) b.Color(color);
            }
            auto grid = c.grid.as<muxc::Grid>();
            if (first)
            {
                auto r = grid.Resources();
                for (auto const& [name, b] : c.brushes) r.Insert(box_value(name), b);
                for (auto const& a : kAccentKeys)
                    if (auto it = c.brushes.find(a.base); it != c.brushes.end()) r.Insert(box_value(a.key), it->second);
                c.host.Foreground(c.brushes[L"TextFillColorPrimaryBrush"]);
            }
            auto theme = k.light ? mux::ElementTheme::Light : mux::ElementTheme::Dark;
            if (grid.RequestedTheme() != theme) grid.RequestedTheme(theme);
            if (!k.font.empty()) c.host.FontFamily(mux::Media::FontFamily(k.font));
            else c.host.ClearValue(muxc::ContentPresenter::FontFamilyProperty());
        }

        Model ReadModel(JsonObject const& o)
        {
            Model m;
            m.id = (long long)Number(o, L"id");
            m.kind = Str(o, L"kind");
            m.size = Str(o, L"size");
            m.w = Number(o, L"w");
            m.h = Number(o, L"h");
            m.edges = Bool(o, L"edges");
            m.opts = o.GetNamedObject(L"opts", JsonObject());
            auto k = o.GetNamedObject(L"look", JsonObject());
            m.look.light = Bool(k, L"light");
            m.look.fg = ToColor(Str(k, L"fg"), m.look.fg);
            m.look.fg2 = ToColor(Str(k, L"fg2"), m.look.fg2);
            m.look.fg3 = ToColor(Str(k, L"fg3"), m.look.fg3);
            m.look.line = ToColor(Str(k, L"line"), m.look.line);
            m.look.accent = ToColor(Str(k, L"accent"), m.look.accent);
            m.look.onAccent = ToColor(Str(k, L"onAccent"), m.look.onAccent);
            m.look.font = Str(k, L"font");
            return m;
        }

        std::shared_ptr<Cell> MakeCell(Model const& m, bool wire = true)
        {
            auto c = std::make_shared<Cell>();
            c->m = m;
            std::weak_ptr<Cell> weak = c;
            Ctx ctx;
            ctx.option = [weak](const wchar_t* key, std::wstring const& value)
            {
                auto c = weak.lock();
                if (!c || c->m.Opt(key) == value) return;
                c->m.opts.SetNamedValue(key, JsonValue::CreateStringValue(value));
                auto o = Msg(L"act", (double)c->m.id);
                o.SetNamedValue(L"act", JsonValue::CreateStringValue(L"opt"));
                o.SetNamedValue(L"key", JsonValue::CreateStringValue(key));
                o.SetNamedValue(L"value", JsonValue::CreateStringValue(value));
                g_pipe.Write(o);
                PictureSoon(c);
            };
            ctx.act = [weak](const wchar_t* what, std::wstring const& value)
            {
                auto c = weak.lock();
                if (!c) return;
                auto o = Msg(L"act", (double)c->m.id);
                o.SetNamedValue(L"act", JsonValue::CreateStringValue(L"do"));
                o.SetNamedValue(L"key", JsonValue::CreateStringValue(what));
                o.SetNamedValue(L"value", JsonValue::CreateStringValue(value));
                g_pipe.Write(o);
            };
            ctx.brush = [weak](const wchar_t* name) -> mux::Media::Brush
            {
                auto c = weak.lock();
                if (!c) return nullptr;
                auto it = c->brushes.find(name);
                return it == c->brushes.end() ? nullptr : it->second;
            };
            ctx.changed = [weak] { if (auto c = weak.lock()) PictureSoon(c); };
            c->view = MakeView(m.kind, std::move(ctx));
            if (!c->view) { Log(L"widget %lld: '%s' is not made here", m.id, m.kind.c_str()); return nullptr; }
            c->grid = make_self<CellGrid>();
            c->host = muxc::ContentPresenter();
            c->host.HorizontalContentAlignment(mux::HorizontalAlignment::Stretch);
            c->host.VerticalContentAlignment(mux::VerticalAlignment::Stretch);
            // (A widget has one size, whatever Windows' text size: as the texts the core draws.)
            c->host.IsTextScaleFactorEnabled(false);
            // (A picture is as large as what is painted: with this, always as the widget.)
            c->host.Background(mux::Media::SolidColorBrush(winrt::Microsoft::UI::Colors::Transparent()));
            auto grid = c->grid.as<muxc::Grid>();
            // (Clear, not nothing: its background takes the pointer.)
            grid.Background(mux::Media::SolidColorBrush(winrt::Microsoft::UI::Colors::Transparent()));
            grid.Children().Append(c->host);
            ApplyLook(*c);
            c->host.Content(c->view->Root());
            if (wire) WirePointer(c);
            return c;
        }

        // What `c` is, shown: its size, colors and options.
        void ShowCell(Cell& c)
        {
            auto grid = c.grid.as<muxc::Grid>();
            grid.Width(c.m.w);
            grid.Height(c.m.h);
            ApplyLook(c);
            c.view->Show(c.m);
        }

        // Into the canvas of `screen` (out of the one it was in). Seen only while live.
        void PutIn(Cell& c, int screen)
        {
            if (c.screen == screen) return;
            auto grid = c.grid.as<muxc::Grid>();
            if (auto was = g_layers.find(c.screen); was != g_layers.end() && was->second.canvas)
            {
                uint32_t i = 0;
                if (was->second.canvas.Children().IndexOf(grid, i)) was->second.canvas.Children().RemoveAt(i);
            }
            c.screen = -1;
            auto to = g_layers.find(screen);
            if (to == g_layers.end() || !to->second.canvas) return;
            grid.Opacity(c.live ? 1 : 0);
            grid.IsHitTestVisible(c.live);
            to->second.canvas.Children().Append(grid);
            c.screen = screen;
        }

        // Each widget is in some layer, or no picture can be made of it.
        void HouseAll()
        {
            if (g_layers.empty()) return;
            for (auto const& [id, c] : g_cells)
                if (c->screen < 0) { PutIn(*c, g_layers.begin()->first); PictureSoon(c); }
        }

        // ------------------------------------------------------------ layers

        void CloseLayer(int screen)
        {
            auto it = g_layers.find(screen);
            if (it == g_layers.end()) return;
            auto& l = it->second;
            for (auto const& [id, c] : g_cells)
                if (c->screen == screen) { c->screen = -1; c->live = false; c->pressed = false; }
            Guarded(L"closing a layer", [&]
            {
                if (l.canvas) l.canvas.Children().Clear();
                if (l.source) l.source.Close();
            });
            // (Gone with Explorer, when it ended: no message says so.)
            if (l.window && IsWindow(l.window)) DestroyWindow(l.window);
            g_layers.erase(it);
        }

        void OpenLayer(int screen, Layer l)
        {
            static const wchar_t* cls = [] {
                static WNDCLASSW wc{ 0, LayerProc, 0, 0, GetModuleHandleW(nullptr), nullptr, LoadCursorW(nullptr, IDC_ARROW), nullptr, nullptr, L"DeskboxesWidgets" };
                RegisterClassW(&wc);
                return wc.lpszClassName;
            }();
            // WinUI takes no window that is another program's child: made on its own, and put on the
            // desktop once WinUI is in it.
            l.window = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, cls, L"Deskboxes widgets",
                                       WS_POPUP | WS_CLIPSIBLINGS, 0, 0, l.w, l.h, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
            if (!l.window) { Log(L"layer %d: no window (%lu)", screen, GetLastError()); return; }
            SetLayeredWindowAttributes(l.window, 0, 255, LWA_ALPHA);
            SetWindowRgn(l.window, CreateRectRgn(0, 0, 0, 0), FALSE);
            l.canvas = muxc::Canvas();
            l.source = mux::Hosting::DesktopWindowXamlSource();
            l.source.Initialize(winrt::Microsoft::UI::GetWindowIdFromWindow(l.window));
            l.source.Content(l.canvas);
            // (After the content: WinUI crashes on it before.)
            l.source.SystemBackdrop(make<Clear>());
            if (l.parent)
            {
                SetWindowLongPtrW(l.window, GWL_STYLE, (GetWindowLongPtrW(l.window, GWL_STYLE) & ~WS_POPUP) | WS_CHILD);
                if (!SetParent(l.window, l.parent)) Log(L"layer %d: not put on the desktop (%lu)", screen, GetLastError());
            }
            SetWindowPos(l.window, HWND_TOP, l.x, l.y, l.w, l.h, SWP_NOACTIVATE | SWP_FRAMECHANGED);
            auto bridge = l.source.SiteBridge();
            // (The core's scale for this monitor: a child of Explorer's window has the main one's.)
            bridge.OverrideScale((float)l.scale);
            bridge.MoveAndResize({ 0, 0, l.w, l.h });
            bridge.Show();
            ShowWindow(l.window, SW_SHOWNA);
            HWND window = l.window;
            Log(L"layer %d: %dx%d at %d,%d, scale %.2f, in %p", screen, l.w, l.h, l.x, l.y, l.scale, l.parent);
            g_layers[screen] = std::move(l);
            auto o = Msg(L"layer");
            o.SetNamedValue(L"screen", JsonValue::CreateNumberValue(screen));
            o.SetNamedValue(L"window", JsonValue::CreateNumberValue((double)(intptr_t)window));
            g_pipe.Write(o);
        }

        void OnLayers(JsonArray const& list)
        {
            std::set<int> want;
            for (auto const& v : list)
            {
                auto o = v.GetObject();
                int screen = (int)Number(o, L"screen");
                want.insert(screen);
                Layer l;
                l.parent = (HWND)(intptr_t)Number(o, L"parent");
                l.surface = (HWND)(intptr_t)Number(o, L"surface");
                l.x = (int)Number(o, L"x"); l.y = (int)Number(o, L"y");
                l.w = (int)Number(o, L"w"); l.h = (int)Number(o, L"h");
                l.scale = Number(o, L"scale", 1);
                auto it = g_layers.find(screen);
                if (it != g_layers.end())
                {
                    auto& was = it->second;
                    if (IsWindow(was.window) && was.parent == l.parent && was.surface == l.surface && was.x == l.x && was.y == l.y && was.w == l.w && was.h == l.h && was.scale == l.scale) continue;
                    CloseLayer(screen);
                }
                OpenLayer(screen, std::move(l));
            }
            std::vector<int> gone;
            for (auto const& [s, l] : g_layers) if (!want.count(s)) gone.push_back(s);
            for (int s : gone) CloseLayer(s);
            HouseAll();
        }

        // ------------------------------------------------------------ which are live, and where

        HRGN Shape(JsonObject const& o)
        {
            int x = (int)Number(o, L"x"), y = (int)Number(o, L"y"), w = (int)Number(o, L"w"), h = (int)Number(o, L"h"), r = (int)Number(o, L"r");
            return r > 0 ? CreateRoundRectRgn(x, y, x + w + 1, y + h + 1, 2 * r, 2 * r) : CreateRectRgn(x, y, x + w, y + h);
        }

        // Told once what was just set is on screen: after the frame it is in.
        void TellPlaced(double rev)
        {
            struct Wait { event_token tok{}; int left = 2; };
            auto w = std::make_shared<Wait>();
            w->tok = mux::Media::CompositionTarget::Rendering([w, rev](auto&&, auto&&)
            {
                if (--w->left > 0) return;
                mux::Media::CompositionTarget::Rendering(w->tok);
                auto o = Msg(L"placed");
                o.SetNamedValue(L"rev", JsonValue::CreateNumberValue(rev));
                g_pipe.Write(o);
            });
        }

        void OnPlace(JsonObject const& o)
        {
            Active();
            int screen = (int)Number(o, L"screen");
            auto it = g_layers.find(screen);
            if (it == g_layers.end()) return;
            auto& l = it->second;
            std::set<long long> on;
            HRGN all = CreateRectRgn(0, 0, 0, 0);
            for (auto const& v : o.GetNamedArray(L"on", JsonArray()))
            {
                auto p = v.GetObject();
                long long id = (long long)Number(p, L"id");
                auto c = g_cells.find(id);
                if (c == g_cells.end()) continue;
                on.insert(id);
                auto& cell = *c->second;
                PutIn(cell, screen);
                auto grid = cell.grid.as<muxc::Grid>();
                muxc::Canvas::SetLeft(grid, Number(p, L"x") / l.scale);
                muxc::Canvas::SetTop(grid, Number(p, L"y") / l.scale);
                cell.live = true;
                grid.Opacity(1);
                grid.IsHitTestVisible(true);
                HRGN one = Shape(p);
                CombineRgn(all, all, one, RGN_OR);
                DeleteObject(one);
            }
            for (auto const& v : o.GetNamedArray(L"cut", JsonArray()))
            {
                HRGN one = Shape(v.GetObject());
                CombineRgn(all, all, one, RGN_DIFF);
                DeleteObject(one);
            }
            for (auto const& [id, c] : g_cells)
                if (c->screen == screen && c->live && !on.count(id))
                {
                    c->live = false;
                    auto grid = c->grid.as<muxc::Grid>();
                    // (Unseen but there: a picture is still made of it, and a drag goes on.)
                    grid.Opacity(0);
                    if (!c->pressed) grid.IsHitTestVisible(false);
                    if (g_hover == id) Hover(0);
                }
            // (The window takes the region over.)
            SetWindowRgn(l.window, all, TRUE);
            TellPlaced(Number(o, L"rev"));
        }

        void OnWidget(JsonObject const& o)
        {
            auto m = ReadModel(o);
            auto it = g_cells.find(m.id);
            if (it == g_cells.end() || it->second->m.kind != m.kind)
            {
                auto c = MakeCell(m);
                if (!c) return;
                g_cells[m.id] = c;
                it = g_cells.find(m.id);
            }
            auto& c = it->second;
            c->m = m;
            ShowCell(*c);
            HouseAll();
            // Now, or a new or resized one would be an empty card for a while; and again once what it
            // shows has settled (a switch slides over, a list fills).
            c->grid.as<muxc::Grid>().UpdateLayout();
            SendPicture(c);
            PictureSoon(c);
        }

        void OnGone(long long id)
        {
            auto it = g_cells.find(id);
            if (it == g_cells.end()) return;
            auto c = it->second;
            if (c->again) { c->again.Stop(); c->settled.Stop(); }
            if (g_hover == id) g_hover = 0;
            PutIn(*c, -1);
            g_cells.erase(it);
        }

        void Handle(JsonObject const& o)
        {
            if (g_ending) return;
            auto t = Str(o, L"t");
            if (t == L"hello")
            {
                g_core = (HWND)(intptr_t)Number(o, L"core");
                g_pipe.Write(Msg(L"ready"));
            }
            else if (t == L"texts")
            {
                // (Before the widgets, or in another language now.)
                g_texts = o.GetNamedObject(L"list", JsonObject());
                for (auto const& [id, c] : g_cells) { c->view->Show(c->m); PictureSoon(c); }
            }
            else if (t == L"layers") OnLayers(o.GetNamedArray(L"list", JsonArray()));
            else if (t == L"widget") OnWidget(o.GetNamedObject(L"w", JsonObject()));
            else if (t == L"gone") OnGone((long long)Number(o, L"w"));
            else if (t == L"place") OnPlace(o);
            else if (t == L"data")
            {
                auto kind = Str(o, L"kind");
                for (auto const& [id, c] : g_cells)
                    if (c->m.kind == kind) { c->view->Data(o.GetNamedObject(L"value", JsonObject())); PictureSoon(c); }
            }
            else if (t == L"pictures")
                // (The core's are gone, with its graphics device.)
                for (auto const& [id, c] : g_cells) { c->seen = 0; SendPicture(c); }
            else if (t == L"hang") Sleep(60000);   // (tests: a widget that stops answering)
            else if (t == L"quit") mux::Application::Current().Exit();
        }

        void ReaderThread()
        {
            winrt::init_apartment(winrt::apartment_type::multi_threaded);
            if (g_pipe.Connect())
            {
                std::string body;
                while (g_pipe.Read(body))
                {
                    JsonObject o{ nullptr };
                    if (!JsonObject::TryParse(Utf8ToWide(body), o)) { Log(L"pipe: bad message"); continue; }
                    g_ui.TryEnqueue([o] { Guarded(L"a message of the core's", [&] { Handle(o); }); });
                }
            }
            Log(L"pipe: core disconnected; the widget host exits");
            g_ui.TryEnqueue([] { g_ending = true; mux::Application::Current().Exit(); });
            winrt::uninit_apartment();
        }
    }

    bool Start(std::wstring const& pipe)
    {
        g_ui = DispatcherQueue::GetForCurrentThread();
        if (!g_pipe.Listen(pipe)) return false;
        std::thread(ReaderThread).detach();
        return true;
    }

    // ------------------------------------------------------------ one widget's picture

    static winrt::fire_and_forget SavePicture(PictureArgs a)
    {
        int code = 1;
        try
        {
            auto read = [](std::wstring const& path)
            {
                JsonObject o{ nullptr };
                std::ifstream f(path, std::ios::binary);
                if (f) JsonObject::TryParse(Utf8ToWide(std::string((std::istreambuf_iterator<char>(f)), std::istreambuf_iterator<char>())), o);
                return o;
            };
            if (auto o = read(a.texts)) g_texts = o;
            Model m;
            m.id = 1; m.kind = a.kind; m.size = a.size;
            // (`dims` in widgets/mod.rs, for the kinds made here.)
            m.w = a.size == L"s" ? 164 : 344;
            m.h = a.size == L"l" ? 344 : 164;
            m.look.light = a.light;
            if (a.light)
            {
                m.look.fg = { 230, 0, 0, 0 }; m.look.fg2 = { 153, 0, 0, 0 }; m.look.fg3 = { 97, 0, 0, 0 };
                m.look.line = { 23, 0, 0, 0 }; m.look.accent = { 255, 0, 95, 184 }; m.look.onAccent = { 255, 255, 255, 255 };
            }
            m.look.accent = ToColor(a.accent, m.look.accent);
            auto c = MakeCell(m, false);
            if (!c) co_return mux::Application::Current().Exit();
            // (Off every screen: WinUI draws only what is in a window that is shown.)
            Layer l;
            l.x = l.y = -20000; l.w = (int)std::ceil(m.w * a.scale); l.h = (int)std::ceil(m.h * a.scale); l.scale = a.scale;
            OpenLayer(0, std::move(l));
            PutIn(*c, 0);
            c->grid.as<muxc::Grid>().Opacity(1);
            ShowCell(*c);
            if (auto o = read(a.data)) c->view->Data(o);
            else c->view->Sample();
            winrt::apartment_context ui;
            co_await winrt::resume_after(std::chrono::milliseconds(a.wait));
            co_await ui;
            mux::Media::Imaging::RenderTargetBitmap b;
            co_await b.RenderAsync(c->host);
            auto px = co_await b.GetPixelsAsync();
            uint8_t* data = nullptr;
            check_hresult(px.as<::Windows::Storage::Streams::IBufferByteAccess>()->Buffer(&data));
            winrt::Windows::Storage::Streams::InMemoryRandomAccessStream s;
            auto enc = co_await winrt::Windows::Graphics::Imaging::BitmapEncoder::CreateAsync(winrt::Windows::Graphics::Imaging::BitmapEncoder::PngEncoderId(), s);
            enc.SetPixelData(winrt::Windows::Graphics::Imaging::BitmapPixelFormat::Bgra8, winrt::Windows::Graphics::Imaging::BitmapAlphaMode::Premultiplied,
                             b.PixelWidth(), b.PixelHeight(), 96 * a.scale, 96 * a.scale, { data, data + px.Length() });
            co_await enc.FlushAsync();
            winrt::Windows::Storage::Streams::Buffer out((uint32_t)s.Size());
            s.Seek(0);
            auto got = co_await s.ReadAsync(out, out.Capacity(), winrt::Windows::Storage::Streams::InputStreamOptions::None);
            HANDLE f = CreateFileW(a.out.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, 0, nullptr);
            if (f != INVALID_HANDLE_VALUE)
            {
                DWORD n = 0;
                code = WriteFile(f, got.data(), got.Length(), &n, nullptr) && n == got.Length() ? 0 : 1;
                CloseHandle(f);
            }
            Log(L"picture of %s (%s): %dx%d, %s", a.kind.c_str(), a.size.c_str(), b.PixelWidth(), b.PixelHeight(), code ? L"not written" : L"written");
        }
        catch (hresult_error const& e) { Log(L"picture: 0x%08X %s", (unsigned)e.code().value, e.message().c_str()); }
        g_ending = true;
        // (Nothing is left to end in order: what it is for is written.)
        ExitProcess(code);
    }

    void MakePicture(PictureArgs const& a)
    {
        g_ui = DispatcherQueue::GetForCurrentThread();
        SavePicture(a);
    }
}
