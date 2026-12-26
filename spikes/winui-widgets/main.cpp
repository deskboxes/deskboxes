// Throwaway test for the widgets in WinUI: does one WinUI layer work on Explorer's desktop, under a
// surface that stands in for the boxes'?
//
//   --layer    the WinUI layer (a child of the window Explorer's icons are in), with widgets
//   --surface  the stand-in for the boxes' surface, in a process of its own: a box over a widget,
//              and holes in the window where a widget is free to click
//   --shot F   what Explorer's desktop shows now, as a .bmp (also while other windows cover it)
//   --bt       Bluetooth sound outputs (--bt-connect, --bt-disconnect)
//   --list     Explorer's desktop windows, top to bottom
//
//   --at X Y W H     where (pixels on the screen)
//   --exit-after S   ends by itself
//   --log F          what happened
//   --still          no moving parts (for the idle measurement)
//   --scene          a drawn scene in a SwapChainPanel
//   --own            in a window of its own off the desktop (first try)
//   --glass          blurred panes under the widgets
//   --glass-kind N   1: plain red instead (are the panes drawn?), 2: the host backdrop
//   --no-clip        the parent is drawn under its child, too
//   --glass-window   the glass in a window of its own under WinUI's
//   --trim           memory not in use given back once, after 10 s
//   --hang MS        the button stops the layer for that long
//   --late           the window is moved onto the desktop after WinUI is in it
//   --cards N        how many widgets
#include "pch.h"
#include "App.xaml.h"

using namespace winrt;
namespace mux = Microsoft::UI::Xaml;
namespace muxc = Microsoft::UI::Xaml::Controls;
namespace wuc = Windows::UI::Composition;

static std::wstring g_log;
static LARGE_INTEGER g_t0, g_freq;

static double Ms()
{
    LARGE_INTEGER n;
    QueryPerformanceCounter(&n);
    return (n.QuadPart - g_t0.QuadPart) * 1000.0 / g_freq.QuadPart;
}

void Say(const wchar_t* f, ...)
{
    wchar_t b[1024];
    va_list a;
    va_start(a, f);
    _vsnwprintf_s(b, _TRUNCATE, f, a);
    va_end(a);
    if (g_log.empty()) return;
    FILE* o = nullptr;
    if (_wfopen_s(&o, g_log.c_str(), L"a, ccs=UTF-8") || !o) return;
    fwprintf(o, L"%8.1f [%llu] %s\n", Ms(), GetTickCount64(), b);
    fclose(o);
}

struct Args
{
    bool layer = false, bt = false, surface = false, list = false, still = false, scene = false, own = false, late = false, noClear = false, glass = false, noClip = false, glassWindow = false, trim = false;
    std::wstring shot;
    int x = 0, y = 0, w = 900, h = 640, exitAfter = 20, cards = 6, glassKind = 0, btDo = 0, hang = 0;
} g;

static HWND DefView()
{
    HWND p = FindWindowW(L"Progman", nullptr);
    if (HWND d = FindWindowExW(p, nullptr, L"SHELLDLL_DefView", nullptr)) return d;
    HWND found = nullptr;
    EnumWindows([](HWND h, LPARAM l) -> BOOL {
        if (HWND d = FindWindowExW(h, nullptr, L"SHELLDLL_DefView", nullptr)) { *(HWND*)l = d; return FALSE; }
        return TRUE;
    }, (LPARAM)&found);
    if (found) return found;
    if (HWND ww = FindWindowExW(p, nullptr, L"WorkerW", nullptr)) return FindWindowExW(ww, nullptr, L"SHELLDLL_DefView", nullptr);
    return nullptr;
}

static HWND DesktopHost()
{
    HWND d = DefView();
    HWND p = d ? GetParent(d) : nullptr;
    return p ? p : FindWindowW(L"Progman", nullptr);
}

static void ListChildren(HWND of, int depth, FILE* o)
{
    for (HWND c = GetWindow(of, GW_CHILD); c; c = GetWindow(c, GW_HWNDNEXT))
    {
        wchar_t cls[128]{};
        GetClassNameW(c, cls, 128);
        DWORD pid = 0;
        GetWindowThreadProcessId(c, &pid);
        RECT r{};
        GetWindowRect(c, &r);
        fwprintf(o, L"%*s%p %s pid=%lu visible=%d ex=0x%08lX rect=%ld,%ld,%ld,%ld\n", depth * 3, L"", c, cls, pid, IsWindowVisible(c),
            (unsigned long)GetWindowLongW(c, GWL_EXSTYLE), r.left, r.top, r.right, r.bottom);
        if (depth < 3) ListChildren(c, depth + 1, o);
    }
}

// The whole of Explorer's desktop window as the compositor has it, saved as a .bmp.
static bool Shot(const std::wstring& path)
{
    HWND p = FindWindowW(L"Progman", nullptr);
    RECT r{};
    GetWindowRect(p, &r);
    int w = r.right - r.left, h = r.bottom - r.top;
    HDC s = GetDC(nullptr), m = CreateCompatibleDC(s);
    BITMAPINFO bi{ { sizeof(BITMAPINFOHEADER), w, -h, 1, 32, BI_RGB } };
    void* bits = nullptr;
    HBITMAP b = CreateDIBSection(s, &bi, DIB_RGB_COLORS, &bits, nullptr, 0);
    HGDIOBJ old = SelectObject(m, b);
    BOOL ok = PrintWindow(p, m, PW_RENDERFULLCONTENT);
    GdiFlush();
    BITMAPFILEHEADER fh{ 0x4D42, (DWORD)(sizeof(fh) + sizeof(BITMAPINFOHEADER) + w * h * 4), 0, 0, sizeof(fh) + sizeof(BITMAPINFOHEADER) };
    FILE* o = nullptr;
    if (!_wfopen_s(&o, path.c_str(), L"wb") && o)
    {
        fwrite(&fh, sizeof(fh), 1, o);
        fwrite(&bi.bmiHeader, sizeof(BITMAPINFOHEADER), 1, o);
        fwrite(bits, 1, (size_t)w * h * 4, o);
        fclose(o);
    }
    SelectObject(m, old);
    DeleteObject(b);
    DeleteDC(m);
    ReleaseDC(nullptr, s);
    return ok;
}

static void SayMemory(const wchar_t* when)
{
    PROCESS_MEMORY_COUNTERS_EX2 c{ sizeof(c) };
    GetProcessMemoryInfo(GetCurrentProcess(), (PROCESS_MEMORY_COUNTERS*)&c, sizeof(c));
    FILETIME a, b, k, u;
    GetProcessTimes(GetCurrentProcess(), &a, &b, &k, &u);
    auto ms = [](FILETIME f) { return ((uint64_t)f.dwHighDateTime << 32 | f.dwLowDateTime) / 10000.0; };
    Say(L"%s: private working set %.1f MB, private %.1f MB, working set %.1f MB, processor time so far %.1f ms", when,
        c.PrivateWorkingSetSize / 1048576.0, c.PrivateUsage / 1048576.0, c.WorkingSetSize / 1048576.0, ms(k) + ms(u));
}

// The thread's queue and compositor of Windows' own kind (`render/src/glass.rs` does the same).
static wuc::Compositor SystemCompositor()
{
    static winrt::Windows::System::DispatcherQueueController queue{ nullptr };
    static wuc::Compositor c{ nullptr };
    if (c) return c;
    DispatcherQueueOptions o{ sizeof(o), DQTYPE_THREAD_CURRENT, DQTAT_COM_NONE };
    HRESULT hr = CreateDispatcherQueueController(o, reinterpret_cast<ABI::Windows::System::IDispatcherQueueController**>(put_abi(queue)));
    if (FAILED(hr)) Say(L"system queue: 0x%08X (the thread may have one)", hr);
    c = wuc::Compositor();
    return c;
}

// ------------------------------------------------------------ the stand-in for the boxes' surface

static wuc::Desktop::DesktopWindowTarget g_surfaceTarget{ nullptr };
static int g_surfaceClicks = 0;

static LRESULT CALLBACK SurfaceProc(HWND h, UINT m, WPARAM w, LPARAM l)
{
    switch (m)
    {
    case WM_NCHITTEST: return HTCLIENT;
    case WM_MOUSEACTIVATE: return MA_NOACTIVATE;
    case WM_LBUTTONDOWN:
        Say(L"SURFACE click %d at %d,%d", ++g_surfaceClicks, GET_X_LPARAM(l), GET_Y_LPARAM(l));
        return 0;
    case WM_ERASEBKGND: return 1;
    case WM_TIMER: PostQuitMessage(0); return 0;
    case WM_DESTROY: PostQuitMessage(0); return 0;
    }
    return DefWindowProcW(h, m, w, l);
}

// Where the widgets are in the layer (DIPs = pixels here), and the box lying over the second one.
static RECT CardRect(int i)
{
    int col = i % 2, row = i / 2;
    return { 16 + col * 360, 16 + row * 180, 16 + col * 360 + 344, 16 + row * 180 + 164 };
}
static const RECT kBox{ 560, 60, 800, 260 };

static HWND MakeChild(const wchar_t* cls, WNDPROC proc, HWND parent)
{
    WNDCLASSW wc{ 0, proc, 0, 0, GetModuleHandleW(nullptr), nullptr, LoadCursorW(nullptr, IDC_ARROW), nullptr, nullptr, cls };
    RegisterClassW(&wc);
    POINT at{ g.x, g.y };
    if (parent) ScreenToClient(parent, &at);
    HWND h = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | (parent ? 0 : WS_EX_NOACTIVATE), cls, L"spike widgets",
        (parent ? WS_CHILD : WS_POPUP) | WS_CLIPSIBLINGS | (g.noClip ? 0 : WS_CLIPCHILDREN), at.x, at.y, g.w, g.h, parent, nullptr, wc.hInstance, nullptr);
    if (!h) { Say(L"window: error %lu", GetLastError()); return nullptr; }
    SetLayeredWindowAttributes(h, 0, 255, LWA_ALPHA);
    return h;
}

static int SurfaceMode()
{
    winrt::init_apartment(winrt::apartment_type::single_threaded);
    HWND host = g.own ? nullptr : DesktopHost();
    HWND h = MakeChild(L"SpikeSurface", SurfaceProc, host);
    if (!h) return 1;
    auto c = SystemCompositor();
    auto interop = c.as<ABI::Windows::UI::Composition::Desktop::ICompositorDesktopInterop>();
    check_hresult(interop->CreateDesktopWindowTarget(h, false, reinterpret_cast<ABI::Windows::UI::Composition::Desktop::IDesktopWindowTarget**>(put_abi(g_surfaceTarget))));
    auto root = c.CreateContainerVisual();
    g_surfaceTarget.Root(root);
    auto shape = c.CreateShapeVisual();
    shape.Size({ (float)g.w, (float)g.h });
    auto geo = c.CreateRoundedRectangleGeometry();
    geo.Offset({ (float)kBox.left, (float)kBox.top });
    geo.Size({ (float)(kBox.right - kBox.left), (float)(kBox.bottom - kBox.top) });
    geo.CornerRadius({ 12, 12 });
    auto s = c.CreateSpriteShape(geo);
    s.FillBrush(c.CreateColorBrush({ 200, 30, 90, 200 }));
    shape.Shapes().Append(s);
    root.Children().InsertAtTop(shape);

    // Holes: each widget, but where the box lies over it.
    HRGN rgn = CreateRectRgn(0, 0, g.w, g.h), box = CreateRectRgn(kBox.left, kBox.top, kBox.right, kBox.bottom);
    for (int i = 0; i < g.cards; ++i)
    {
        RECT r = CardRect(i);
        HRGN one = CreateRectRgn(r.left, r.top, r.right, r.bottom);
        CombineRgn(one, one, box, RGN_DIFF);
        CombineRgn(rgn, rgn, one, RGN_DIFF);
        DeleteObject(one);
    }
    DeleteObject(box);
    int set = SetWindowRgn(h, rgn, TRUE);
    SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    Say(L"SURFACE window %p in %p, region set %d", h, host, set);
    SetTimer(h, 1, g.exitAfter * 1000, nullptr);
    MSG m;
    while (GetMessageW(&m, nullptr, 0, 0)) { TranslateMessage(&m); DispatchMessageW(&m); }
    Say(L"SURFACE ends");
    return 0;
}

// ------------------------------------------------------------ the glass, under WinUI in the same window

namespace fx = Windows::Graphics::Effects;
namespace afx = ABI::Windows::Graphics::Effects;

struct Blur : implements<Blur, fx::IGraphicsEffect, fx::IGraphicsEffectSource, afx::IGraphicsEffectD2D1Interop>
{
    float sigma;
    fx::IGraphicsEffectSource src;
    Blur(float s, fx::IGraphicsEffectSource const& from) : sigma(s), src(from) {}
    hstring Name() { return L"blur"; }
    void Name(hstring const&) {}
    IFACEMETHODIMP GetEffectId(GUID* id) noexcept override { *id = CLSID_D2D1GaussianBlur; return S_OK; }
    IFACEMETHODIMP GetNamedPropertyMapping(LPCWSTR, UINT*, afx::GRAPHICS_EFFECT_PROPERTY_MAPPING*) noexcept override { return E_INVALIDARG; }
    IFACEMETHODIMP GetPropertyCount(UINT* n) noexcept override { *n = 3; return S_OK; }
    IFACEMETHODIMP GetProperty(UINT i, ABI::Windows::Foundation::IPropertyValue** v) noexcept override
    {
        try
        {
            auto o = i == 0 ? Windows::Foundation::PropertyValue::CreateSingle(sigma)
                            : Windows::Foundation::PropertyValue::CreateUInt32(i == 1 ? (uint32_t)D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED : (uint32_t)D2D1_BORDER_MODE_HARD);
            o.as(guid_of<Windows::Foundation::IPropertyValue>(), reinterpret_cast<void**>(v));
            return S_OK;
        }
        catch (...) { return to_hresult(); }
    }
    IFACEMETHODIMP GetSource(UINT, afx::IGraphicsEffectSource** s) noexcept override { copy_to_abi(src, *reinterpret_cast<void**>(s)); return S_OK; }
    IFACEMETHODIMP GetSourceCount(UINT* n) noexcept override { *n = 1; return S_OK; }
};

static wuc::Desktop::DesktopWindowTarget g_glass{ nullptr };

static void MakeGlass(HWND h)
{
    auto c = SystemCompositor();
    auto interop = c.as<ABI::Windows::UI::Composition::Desktop::ICompositorDesktopInterop>();
    check_hresult(interop->CreateDesktopWindowTarget(h, false, reinterpret_cast<ABI::Windows::UI::Composition::Desktop::IDesktopWindowTarget**>(put_abi(g_glass))));
    auto root = c.CreateContainerVisual();
    g_glass.Root(root);
    auto factory = c.CreateEffectFactory(make<Blur>(20.0f, wuc::CompositionEffectSourceParameter(L"back")));
    for (int i = 0; i < g.cards && i < 6; ++i)
    {
        RECT r = CardRect(i);
        auto v = c.CreateSpriteVisual();
        auto b = factory.CreateBrush();
        b.SetSourceParameter(L"back", g.glassKind == 2 ? c.CreateHostBackdropBrush() : c.CreateBackdropBrush());
        if (g.glassKind == 1) v.Brush(c.CreateColorBrush({ 255, 200, 30, 30 }));
        else v.Brush(b);
        v.Offset({ (float)r.left, (float)r.top, 0 });
        v.Size({ 344, 164 });
        auto clip = c.CreateRectangleClip(0, 0, 344, 164, { 8, 8 }, { 8, 8 }, { 8, 8 }, { 8, 8 });
        v.Clip(clip);
        root.Children().InsertAtTop(v);
    }
    Say(L"glass made");
}

// ------------------------------------------------------------ the WinUI layer

struct Clear : mux::Media::SystemBackdropT<Clear>
{
    using Target = Microsoft::UI::Composition::ICompositionSupportsSystemBackdrop;
    void OnTargetConnected(Target const& t, mux::XamlRoot const&)
    {
        Say(L"backdrop: connected");
        auto c = SystemCompositor();
        Say(L"backdrop: compositor");
        auto b = c.CreateColorBrush({ 0, 0, 0, 0 });
        t.SystemBackdrop(b);
        Say(L"backdrop: clear");
    }
    void OnTargetDisconnected(Target const& t) { t.SystemBackdrop(nullptr); }
};

static HWND g_layer = nullptr, g_island = nullptr;
static mux::Hosting::DesktopWindowXamlSource g_source{ nullptr };
static Microsoft::UI::Dispatching::DispatcherQueueTimer g_end{ nullptr }, g_probe{ nullptr }, g_sceneTimer{ nullptr };
static com_ptr<IDXGISwapChain1> g_chain;
static com_ptr<ID2D1DeviceContext> g_dc;
static com_ptr<ID3D11Device> g_d3d;

static LRESULT CALLBACK LayerProc(HWND h, UINT m, WPARAM w, LPARAM l)
{
    if (m == WM_ERASEBKGND) return 1;
    if (m == WM_LBUTTONDOWN) Say(L"LAYER's own window got a click at %d,%d", GET_X_LPARAM(l), GET_Y_LPARAM(l));
    if (m == WM_DESTROY && h == g_layer)
    {
        Say(L"LAYER window destroyed");
        g_layer = nullptr;
        g_glass = nullptr;
        try { if (auto was = std::exchange(g_source, nullptr)) was.Close(); Say(L"LAYER source closed"); }
        catch (hresult_error const& e) { Say(L"LAYER source close: 0x%08X", (uint32_t)e.code()); }
    }
    return DefWindowProcW(h, m, w, l);
}

static std::wstring CardXaml(int i, const wchar_t* inner)
{
    RECT r = CardRect(i);
    wchar_t b[512];
    swprintf_s(b, L"<Border Canvas.Left=\"%ld\" Canvas.Top=\"%ld\" Width=\"344\" Height=\"164\" CornerRadius=\"8\" Background=\"#99202020\" BorderBrush=\"#22FFFFFF\" BorderThickness=\"1\" Padding=\"16\">", r.left, r.top);
    return std::wstring(b) + inner + L"</Border>";
}

static void DrawScene(float t)
{
    if (!g_dc) return;
    g_dc->BeginDraw();
    g_dc->Clear(D2D1::ColorF(0.10f, 0.22f, 0.45f, 1.0f));
    com_ptr<ID2D1SolidColorBrush> b;
    g_dc->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 0.35f), b.put());
    for (int i = 0; i < 40; ++i)
    {
        float x = std::fmod(i * 53.0f + t * 12.0f, 344.0f), y = std::fmod(i * 31.0f + t * 90.0f, 164.0f);
        g_dc->DrawLine({ x, y }, { x - 2, y + 10 }, b.get(), 1.2f);
    }
    g_dc->EndDraw();
    g_chain->Present(1, 0);
}

static void MakeScene(muxc::SwapChainPanel const& p)
{
    UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    check_hresult(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, flags, nullptr, 0, D3D11_SDK_VERSION, g_d3d.put(), nullptr, nullptr));
    auto dxgi = g_d3d.as<IDXGIDevice1>();
    com_ptr<IDXGIAdapter> ad;
    check_hresult(dxgi->GetAdapter(ad.put()));
    com_ptr<IDXGIFactory2> f;
    check_hresult(ad->GetParent(IID_PPV_ARGS(f.put())));
    DXGI_SWAP_CHAIN_DESC1 d{};
    d.Width = 344; d.Height = 164; d.Format = DXGI_FORMAT_B8G8R8A8_UNORM; d.SampleDesc.Count = 1;
    d.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT; d.BufferCount = 2; d.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
    d.AlphaMode = DXGI_ALPHA_MODE_PREMULTIPLIED;
    check_hresult(f->CreateSwapChainForComposition(g_d3d.get(), &d, nullptr, g_chain.put()));
    com_ptr<ID2D1Factory1> d2f;
    check_hresult(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, __uuidof(ID2D1Factory1), d2f.put_void()));
    com_ptr<ID2D1Device> dev;
    check_hresult(d2f->CreateDevice(dxgi.get(), dev.put()));
    check_hresult(dev->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, g_dc.put()));
    com_ptr<IDXGISurface> s;
    check_hresult(g_chain->GetBuffer(0, IID_PPV_ARGS(s.put())));
    com_ptr<ID2D1Bitmap1> bmp;
    auto bp = D2D1::BitmapProperties1(D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
    check_hresult(g_dc->CreateBitmapFromDxgiSurface(s.get(), &bp, bmp.put()));
    g_dc->SetTarget(bmp.get());
    check_hresult(p.as<ISwapChainPanelNative>()->SetSwapChain(g_chain.get()));
    DrawScene(0);
    if (g.still) return;
    g_sceneTimer = p.DispatcherQueue().CreateTimer();
    g_sceneTimer.Interval(std::chrono::milliseconds(33));
    g_sceneTimer.Tick([](auto&&, auto&&) { DrawScene((float)(Ms() / 1000.0)); });
    g_sceneTimer.Start();
}

static void BuildLayer()
{
    HWND host = g.own ? nullptr : DesktopHost();
    // (--late: the window is made off the desktop, and moved there once WinUI is in it.)
    g_layer = MakeChild(L"SpikeLayer", LayerProc, g.late ? nullptr : host);
    if (!g_layer) return;
    Say(L"step: window");
    g_source = mux::Hosting::DesktopWindowXamlSource();
    Say(L"step: source");
    g_source.Initialize(Microsoft::UI::GetWindowIdFromWindow(g_layer));
    Say(L"step: initialized");
    if (g.late)
    {
        SetWindowLongPtrW(g_layer, GWL_STYLE, (GetWindowLongPtrW(g_layer, GWL_STYLE) & ~WS_POPUP) | WS_CHILD);
        HWND was = SetParent(g_layer, host);
        Say(L"step: moved to the desktop, was %p, error %lu", was, was ? 0 : GetLastError());
        POINT at{ g.x, g.y };
        ScreenToClient(host, &at);
        SetWindowPos(g_layer, HWND_TOP, at.x, at.y, g.w, g.h, SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }

    std::wstring x = L"<Canvas xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" xmlns:x=\"http://schemas.microsoft.com/winfx/2006/xaml\" RequestedTheme=\"Dark\">";
    const wchar_t* inner[6] = {
        L"<StackPanel Spacing=\"8\"><TextBlock Text=\"Bluetooth\" Style=\"{ThemeResource BodyStrongTextBlockStyle}\"/><Button x:Name=\"Btn\" AutomationProperties.Name=\"Connect headphones\" Content=\"Connect headphones\"/><ToggleSwitch x:Name=\"Tog\" Header=\"\" AutomationProperties.Name=\"Bluetooth on\"/></StackPanel>",
        L"<StackPanel Spacing=\"8\"><TextBlock Text=\"Under the box\" Style=\"{ThemeResource BodyStrongTextBlockStyle}\"/><Slider x:Name=\"Sli\" AutomationProperties.Name=\"Volume\" Value=\"40\"/><ProgressBar Value=\"60\"/></StackPanel>",
        L"<StackPanel Spacing=\"8\"><TextBlock Text=\"Note\" Style=\"{ThemeResource BodyStrongTextBlockStyle}\"/><TextBox x:Name=\"Txt\" AutomationProperties.Name=\"Note text\" AcceptsReturn=\"True\" Height=\"84\"/></StackPanel>",
        L"<ListView x:Name=\"Lst\" AutomationProperties.Name=\"Tasks\" SelectionMode=\"None\" IsItemClickEnabled=\"True\"/>",
        L"<StackPanel Spacing=\"8\"><TextBlock Text=\"Drop-down\" Style=\"{ThemeResource BodyStrongTextBlockStyle}\"/><ComboBox x:Name=\"Cmb\" AutomationProperties.Name=\"Sound output\" SelectedIndex=\"0\"><x:String>Speakers</x:String><x:String>Headphones</x:String><x:String>Monitor</x:String></ComboBox></StackPanel>",
        L"<Grid x:Name=\"Scn\" Margin=\"-16\"><TextBlock Text=\"21°\" FontSize=\"40\" Margin=\"16\" Canvas.ZIndex=\"1\"/></Grid>",
    };
    for (int i = 0; i < g.cards; ++i) x += CardXaml(i, inner[i % 6]);
    // (Names have to be unique: more than six are only for the memory measurement.)
    if (g.cards > 6)
    {
        std::wstring y;
        size_t from = 0;
        for (size_t p; (p = x.find(L" x:Name=\"", from)) != std::wstring::npos;) { size_t q = x.find(L'"', p + 9); y += x.substr(from, p - from); from = q + 1; }
        x = y + x.substr(from);
    }
    x += L"</Canvas>";
    auto root = mux::Markup::XamlReader::Load(x).as<mux::FrameworkElement>();
    if (auto b = root.FindName(L"Btn").try_as<muxc::Button>())
        b.Click([n = 0](auto&& s, auto&&) mutable { Say(L"WIDGET button click %d", ++n);
            if (g.hang) { Say(L"WIDGET hangs for %d ms", g.hang); Sleep(g.hang); Say(L"WIDGET is back"); } s.template as<muxc::Button>().Content(box_value(L"Clicked " + to_hstring(n))); });
    if (auto b = root.FindName(L"Tog").try_as<muxc::ToggleSwitch>())
        b.Toggled([](auto&& s, auto&&) { Say(L"WIDGET switch %d", (int)s.template as<muxc::ToggleSwitch>().IsOn()); });
    if (auto b = root.FindName(L"Sli").try_as<muxc::Slider>())
        b.ValueChanged([](auto&&, auto&& e) { Say(L"WIDGET slider %.0f", e.NewValue()); });
    if (auto b = root.FindName(L"Txt").try_as<muxc::TextBox>())
    {
        b.GotFocus([](auto&&, auto&&) { Say(L"WIDGET text focused"); });
        b.LostFocus([](auto&&, auto&&) { Say(L"WIDGET text lost focus"); });
        b.TextChanged([](auto&& s, auto&&) { Say(L"WIDGET text '%s'", s.template as<muxc::TextBox>().Text().c_str()); });
    }
    if (auto b = root.FindName(L"Cmb").try_as<muxc::ComboBox>())
    {
        b.DropDownOpened([](auto&&, auto&&) { Say(L"WIDGET drop-down open"); });
        b.SelectionChanged([](auto&& s, auto&&) { Say(L"WIDGET drop-down chose %d", s.template as<muxc::ComboBox>().SelectedIndex()); });
    }
    if (auto b = root.FindName(L"Lst").try_as<muxc::ListView>())
    {
        for (int i = 1; i <= 50; ++i) b.Items().Append(box_value(L"Task " + to_hstring(i)));
        b.ItemClick([](auto&&, auto&& e) { Say(L"WIDGET list '%s'", unbox_value<hstring>(e.ClickedItem()).c_str()); });
    }
    if (g.scene)
        if (auto grid = root.FindName(L"Scn").try_as<muxc::Grid>())
        {
            muxc::SwapChainPanel p;
            grid.Children().InsertAt(0, p);
            p.Loaded([p](auto&&, auto&&) { try { MakeScene(p); Say(L"scene made"); } catch (hresult_error const& e) { Say(L"scene: 0x%08X %s", (uint32_t)e.code(), e.message().c_str()); } });
        }
    root.Loaded([](auto&&, auto&&) { Say(L"LAYER loaded"); });
    g_source.Content(root);
    Say(L"step: content");
    // (Before there is content, WinUI crashes on this.)
    if (!g.noClear) g_source.SystemBackdrop(make<Clear>());
    Say(L"step: backdrop set");

    if (g.glass) { try {
        HWND on = g_layer;
        // (A window of its own for the glass, right under WinUI's.)
        if (g.glassWindow) { on = MakeChild(L"SpikeGlass", LayerProc, host); SetWindowPos(on, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW); }
        MakeGlass(on); } catch (hresult_error const& e) { Say(L"glass: 0x%08X %s", (uint32_t)e.code(), e.message().c_str()); } }
    auto bridge = g_source.SiteBridge();
    g_island = Microsoft::UI::GetWindowFromWindowId(bridge.WindowId());
    bridge.MoveAndResize({ 0, 0, g.w, g.h });
    bridge.Show();
    SetWindowPos(g_layer, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    wchar_t cls[128]{};
    GetClassNameW(g_island, cls, 128);
    Say(L"LAYER window %p in %p, island %p (%s) ex=0x%08lX", g_layer, host, g_island, cls, (unsigned long)GetWindowLongW(g_island, GWL_EXSTYLE));

    static event_token frame;
    frame = mux::Media::CompositionTarget::Rendering([](auto&&, auto&&) {
        Say(L"LAYER first frame");
        mux::Media::CompositionTarget::Rendering(frame);
    });
}

// A window nobody sees, told when Explorer has made a new desktop.
static LRESULT CALLBACK ListenProc(HWND h, UINT m, WPARAM w, LPARAM l)
{
    static const UINT made = RegisterWindowMessageW(L"TaskbarCreated");
    if (m == made || m == WM_TIMER)
    {
        if (m == made) Say(L"EXPLORER is back");
        KillTimer(h, 1);
        if (g_layer && IsWindow(g_layer)) return 0;
        if (!DefView()) { SetTimer(h, 1, 200, nullptr); return 0; }
        // (Explorer killed: its children go without a WM_DESTROY. What was in them has to be let go of.)
        g_layer = nullptr;
        g_glass = nullptr;
        if (g_sceneTimer) { g_sceneTimer.Stop(); g_sceneTimer = nullptr; }
        g_dc = nullptr; g_chain = nullptr; g_d3d = nullptr;
        try { if (auto was = std::exchange(g_source, nullptr)) was.Close(); }
        catch (hresult_error const& e) { Say(L"old source close: 0x%08X", (uint32_t)e.code()); }
        try { BuildLayer(); Say(L"LAYER made again"); }
        catch (hresult_error const& e) { Say(L"LAYER again failed: 0x%08X %s", (uint32_t)e.code(), e.message().c_str()); }
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}

static void Launched()
{
    Say(L"LAYER launched");
    mux::Application::Current().DispatcherShutdownMode(mux::DispatcherShutdownMode::OnExplicitShutdown);
    WNDCLASSW wc{ 0, ListenProc, 0, 0, GetModuleHandleW(nullptr), nullptr, nullptr, nullptr, nullptr, L"SpikeListen" };
    RegisterClassW(&wc);
    CreateWindowExW(0, wc.lpszClassName, L"", WS_POPUP, 0, 0, 0, 0, nullptr, nullptr, wc.hInstance, nullptr);
    BuildLayer();
    if (!g_layer) { mux::Application::Current().Exit(); return; }
    auto q = Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread();
    g_probe = q.CreateTimer();
    g_probe.Interval(std::chrono::seconds(5));
    g_probe.Tick([n = 0](auto&&, auto&&) mutable {
        SayMemory(L"MEMORY");
        // (Once, at 10 s, as the menu host does after a menu.)
        if (++n == 2 && g.trim)
        {
            if (g_d3d) g_d3d.as<IDXGIDevice3>()->Trim();
            SetProcessWorkingSetSize(GetCurrentProcess(), (SIZE_T)-1, (SIZE_T)-1);
            Say(L"trimmed");
        }
    });
    g_probe.Start();
    g_end = q.CreateTimer();
    g_end.Interval(std::chrono::seconds(g.exitAfter));
    g_end.Tick([](auto&&, auto&&) {
        Say(L"LAYER ends");
        if (g_source) g_source.Close();
        if (IsWindow(g_layer)) DestroyWindow(g_layer);
        mux::Application::Current().Exit();
    });
    g_end.Start();
}

static LONG WINAPI Crashed(EXCEPTION_POINTERS* e)
{
    void* at = e->ExceptionRecord->ExceptionAddress;
    HMODULE m = nullptr;
    wchar_t n[MAX_PATH]{};
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCWSTR)at, &m);
    GetModuleFileNameW(m, n, MAX_PATH);
    static int said = 0;
    if (said++ < 12) Say(L"exception 0x%08X at %s+0x%llX", e->ExceptionRecord->ExceptionCode, wcsrchr(n, L'\\') ? wcsrchr(n, L'\\') + 1 : n, (unsigned long long)((char*)at - (char*)m));
    return EXCEPTION_CONTINUE_SEARCH;
}

// ------------------------------------------------------------ Bluetooth headphones and speakers
// Each sound output's path to its driver; a Bluetooth one takes "connect" and "disconnect" there.

static int BluetoothMode()
{
    winrt::init_apartment();
    auto en = create_instance<IMMDeviceEnumerator>(__uuidof(MMDeviceEnumerator));
    com_ptr<IMMDeviceCollection> all;
    check_hresult(en->EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE | DEVICE_STATE_UNPLUGGED | DEVICE_STATE_NOTPRESENT, all.put()));
    UINT n = 0;
    all->GetCount(&n);
    Say(L"BLUETOOTH: %u sound outputs known", n);
    int asked = 0;
    for (UINT i = 0; i < n; ++i)
    {
        com_ptr<IMMDevice> d;
        if (FAILED(all->Item(i, d.put()))) continue;
        DWORD st = 0;
        d->GetState(&st);
        com_ptr<IDeviceTopology> top;
        com_ptr<IConnector> from;
        LPWSTR id = nullptr;
        if (FAILED(d->Activate(__uuidof(IDeviceTopology), CLSCTX_ALL, nullptr, top.put_void())) || FAILED(top->GetConnector(0, from.put())) || FAILED(from->GetDeviceIdConnectedTo(&id))) continue;
        std::wstring path = id;
        CoTaskMemFree(id);
        bool bt = path.find(L"bth") != std::wstring::npos;
        if (!bt) continue;
        com_ptr<IMMDevice> filter;
        com_ptr<IKsControl> ks;
        HRESULT h1 = en->GetDevice(path.c_str(), filter.put()), h2 = E_FAIL, h3 = E_FAIL;
        ULONG support = 0, got = 0;
        if (SUCCEEDED(h1)) h2 = filter->Activate(__uuidof(IKsControl), CLSCTX_ALL, nullptr, ks.put_void());
        if (SUCCEEDED(h2))
        {
            KSPROPERTY p{ { { KSPROPSETID_BtAudio, KSPROPERTY_ONESHOT_RECONNECT, KSPROPERTY_TYPE_BASICSUPPORT } } };
            h3 = ks->KsProperty(&p, sizeof(p), &support, sizeof(support), &got);
        }
        // (Its name is not written down.)
        Say(L"BLUETOOTH output %u: %s, state %lu, driver 0x%08X, control 0x%08X, connect supported 0x%08X (0x%lX)", i,
            path.find(L"hfenum") != std::wstring::npos ? L"hands-free" : L"stereo", st, h1, h2, h3, support);
        if (g.btDo && SUCCEEDED(h2))
        {
            KSPROPERTY p{ { { KSPROPSETID_BtAudio, (ULONG)(g.btDo == 1 ? KSPROPERTY_ONESHOT_RECONNECT : KSPROPERTY_ONESHOT_DISCONNECT), KSPROPERTY_TYPE_GET } } };
            double t = Ms();
            HRESULT h = ks->KsProperty(&p, sizeof(p), nullptr, 0, &got);
            Say(L"BLUETOOTH %s asked: 0x%08X in %.0f ms", g.btDo == 1 ? L"connect" : L"disconnect", h, Ms() - t);
            ++asked;
        }
    }
    if (g.btDo) { Sleep(6000); Say(L"BLUETOOTH asked %d", asked); g.btDo = 0; }
    return 0;
}

int WINAPI wWinMain(HINSTANCE, HINSTANCE, LPWSTR, int)
{
    AddVectoredExceptionHandler(1, Crashed);
    QueryPerformanceFrequency(&g_freq);
    QueryPerformanceCounter(&g_t0);
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    int n = 0;
    LPWSTR* a = CommandLineToArgvW(GetCommandLineW(), &n);
    for (int i = 1; i < n; ++i)
    {
        std::wstring s = a[i];
        auto num = [&] { return i + 1 < n ? _wtoi(a[++i]) : 0; };
        if (s == L"--layer") g.layer = true;
        else if (s == L"--surface") g.surface = true;
        else if (s == L"--list") g.list = true;
        else if (s == L"--still") g.still = true;
        else if (s == L"--scene") g.scene = true;
        else if (s == L"--own") g.own = true;
        else if (s == L"--bt") g.bt = true;
        else if (s == L"--bt-connect") { g.bt = true; g.btDo = 1; }
        else if (s == L"--bt-disconnect") { g.bt = true; g.btDo = 2; }
        else if (s == L"--late") g.late = true;
        else if (s == L"--trim") g.trim = true;
        else if (s == L"--glass") g.glass = true;
        else if (s == L"--no-clip") g.noClip = true;
        else if (s == L"--glass-window") g.glass = g.glassWindow = true;
        else if (s == L"--glass-kind") g.glassKind = num();
        else if (s == L"--no-clear") g.noClear = true;
        else if (s == L"--shot" && i + 1 < n) g.shot = a[++i];
        else if (s == L"--log" && i + 1 < n) g_log = a[++i];
        else if (s == L"--exit-after") g.exitAfter = num();
        else if (s == L"--cards") g.cards = num();
        else if (s == L"--hang") g.hang = num();
        else if (s == L"--at") { g.x = num(); g.y = num(); g.w = num(); g.h = num(); }
    }
    LocalFree(a);
    if (g.list)
    {
        FILE* o = nullptr;
        if (_wfopen_s(&o, g_log.c_str(), L"a, ccs=UTF-8") || !o) return 1;
        HWND p = FindWindowW(L"Progman", nullptr);
        fwprintf(o, L"Progman %p, icons are in %p\n", p, DesktopHost());
        ListChildren(p, 1, o);
        fclose(o);
        return 0;
    }
    if (!g.shot.empty()) { bool ok = Shot(g.shot); Say(L"shot %s: %d", g.shot.c_str(), ok); return ok ? 0 : 1; }
    if (g.bt) { try { return BluetoothMode(); } catch (hresult_error const& e) { Say(L"BLUETOOTH: 0x%08X", (uint32_t)e.code()); return 1; } }
    if (g.surface) return SurfaceMode();
    if (!g.layer) return 2;
    winrt::init_apartment(winrt::apartment_type::single_threaded);
    g_onLaunched = [] {
        try { Launched(); }
        catch (hresult_error const& e) { Say(L"LAYER failed: 0x%08X %s", (uint32_t)e.code(), e.message().c_str()); mux::Application::Current().Exit(); }
    };
    mux::Application::Start([](auto&&) { make<SpikeWidgets::implementation::App>(); });
    Say(L"LAYER process ends");
    return 0;
}
