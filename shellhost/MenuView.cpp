// The context menu view: a WinUI CommandBarFlyout, the control Explorer itself uses on
// Windows 11 26H2 (verified with UI Automation: PopupWindowSiteBridge windows, AppBarButtons,
// AutomationId = canonical verb). Primary commands = the command row; secondary commands = the
// list. The flyout is a windowed popup anchored to a 1x1, fully transparent context-menu window
// at the cursor.

#include "pch.h"
#include <dwmapi.h>
#include <wincodec.h>
#include "MenuView.h"
#include "Log.h"
#include "MenuOpacity.h"
#include "GlassFont.h"
#include "MenuGlass.h"
#include "MenuSymbols.h"
#include <winrt/Microsoft.UI.Xaml.Shapes.h>
#include <winrt/Microsoft.UI.Text.h>
#include <dwrite.h>
#pragma comment(lib, "dwrite.lib")
#include <winrt/Microsoft.UI.Composition.SystemBackdrops.h>
#include <winrt/Windows.Storage.Streams.h>
#include <winrt/Microsoft.UI.Xaml.Automation.h>
#include <winrt/Microsoft.UI.Xaml.Media.Animation.h>
#include <shcore.h>
#include <shellscalingapi.h>
#include <winrt/Windows.UI.Xaml.Interop.h>

using namespace winrt;
using namespace winrt::Microsoft::UI::Xaml;
namespace mux = winrt::Microsoft::UI::Xaml;
namespace muxc = winrt::Microsoft::UI::Xaml::Controls;

namespace dbx
{
    // ---- icons ---------------------------------------------------------------------------
    static std::vector<uint8_t> DibPixels(HBITMAP bmp, int& w, int& h)
    {
        BITMAP bm{};
        if (!GetObjectW(bmp, sizeof(bm), &bm)) return {};
        w = bm.bmWidth; h = std::abs(bm.bmHeight);
        BITMAPINFO bi{}; bi.bmiHeader.biSize = sizeof(bi.bmiHeader);
        bi.bmiHeader.biWidth = w; bi.bmiHeader.biHeight = -h; bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32; bi.bmiHeader.biCompression = BI_RGB;
        std::vector<uint8_t> px((size_t)w * h * 4);
        HDC dc = GetDC(nullptr);
        int ok = GetDIBits(dc, bmp, 0, h, px.data(), &bi, DIB_RGB_COLORS);
        ReleaseDC(nullptr, dc);
        if (!ok) return {};
        return px;
    }

    static mux::Media::ImageSource ToImage(std::vector<uint8_t>& px, int w, int h, bool premultiply)
    {
        if (px.empty() || w <= 0 || h <= 0) return nullptr;
        if (premultiply)
            for (size_t i = 0; i < px.size(); i += 4)
            {
                uint8_t a = px[i + 3];
                px[i] = (uint8_t)(px[i] * a / 255); px[i + 1] = (uint8_t)(px[i + 1] * a / 255); px[i + 2] = (uint8_t)(px[i + 2] * a / 255);
            }
        mux::Media::Imaging::WriteableBitmap wb(w, h);
        memcpy(wb.PixelBuffer().data(), px.data(), px.size());
        wb.Invalidate();
        return wb;
    }

    static mux::Media::ImageSource ImageFromIcon(HICON icon)
    {
        ICONINFO ii{};
        if (!icon || !GetIconInfo(icon, &ii)) return nullptr;
        int w = 0, h = 0;
        auto px = ii.hbmColor ? DibPixels(ii.hbmColor, w, h) : std::vector<uint8_t>{};
        bool anyAlpha = false;
        for (size_t i = 3; i < px.size(); i += 4) if (px[i]) { anyAlpha = true; break; }
        if (!px.empty() && !anyAlpha && ii.hbmMask)
        {
            // Old-style icon: transparency comes from the AND mask.
            int mw = 0, mh = 0;
            auto mask = DibPixels(ii.hbmMask, mw, mh);
            for (int y = 0; y < h; ++y) for (int x = 0; x < w; ++x)
            {
                size_t i = ((size_t)y * w + x) * 4;
                px[i + 3] = (mask.size() > i && mask[i] == 0) ? 255 : 0;
            }
        }
        if (ii.hbmColor) DeleteObject(ii.hbmColor);
        if (ii.hbmMask) DeleteObject(ii.hbmMask);
        return ToImage(px, w, h, true);
    }

    static bool IsImageFile(const std::wstring& p)
    {
        const wchar_t* x = PathFindExtensionW(p.c_str());
        return x && (_wcsicmp(x, L".png") == 0 || _wcsicmp(x, L".jpg") == 0 || _wcsicmp(x, L".jpeg") == 0 || _wcsicmp(x, L".bmp") == 0);
    }

    // By what is in it, not its name: any kind Windows can read (many a downloaded ".png" is WebP).
    static bool IsPicture(const std::wstring& p)
    {
        if (!PathFileExistsW(p.c_str()) || PathIsDirectoryW(p.c_str())) return false;
        winrt::com_ptr<IWICImagingFactory> f;
        winrt::com_ptr<IWICBitmapDecoder> d;
        return SUCCEEDED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(f.put()))) &&
               SUCCEEDED(f->CreateDecoderFromFilename(p.c_str(), nullptr, GENERIC_READ, WICDecodeMetadataCacheOnDemand, d.put()));
    }

    static bool IsBmp(const std::wstring& p)
    {
        HANDLE f = CreateFileW(p.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING, 0, nullptr);
        if (f == INVALID_HANDLE_VALUE) return false;
        char b[2]{}; DWORD n = 0;
        ReadFile(f, b, sizeof(b), &n, nullptr);
        CloseHandle(f);
        return n == 2 && b[0] == 'B' && b[1] == 'M';
    }

    // File -> IRandomAccessStream synchronously (no blocking wait on the UI thread).
    static winrt::Windows::Storage::Streams::IRandomAccessStream StreamFromFile(const std::wstring& path)
    {
        winrt::com_ptr<IStream> fs;
        if (FAILED(SHCreateStreamOnFileEx(path.c_str(), STGM_READ | STGM_SHARE_DENY_NONE, 0, FALSE, nullptr, fs.put()))) return nullptr;
        winrt::Windows::Storage::Streams::IRandomAccessStream ras{ nullptr };
        if (FAILED(CreateRandomAccessStreamOverStream(fs.get(), BSOS_DEFAULT, winrt::guid_of<winrt::Windows::Storage::Streams::IRandomAccessStream>(), winrt::put_abi(ras)))) return nullptr;
        return ras;
    }

    static mux::Media::ImageSource BitmapFromFile(const std::wstring& path)
    {
        auto ras = StreamFromFile(path);
        if (!ras) { Log(L"image unreadable: %s", path.c_str()); return nullptr; }
        mux::Media::Imaging::BitmapImage bi;
        bi.SetSourceAsync(ras);
        return bi;
    }

    // Packaged app icons resolve to a plated "Name.scale-NNN.png"; small shell icons use the
    // unplated target-size asset next to it, as the shell does ("Name.targetsize-16_altform-
    // unplated.png", "-lightunplated" in light theme). Falls back to the resolved file.
    static bool DarkTheme();
    static std::wstring TargetSizeVariant(const std::wstring& resolved, int size)
    {
        auto slash = resolved.find_last_of(L'\\');
        auto dot = resolved.find(L'.', slash == std::wstring::npos ? 0 : slash + 1);
        if (dot == std::wstring::npos) return resolved;
        std::wstring base = resolved.substr(0, dot), ext = PathFindExtensionW(resolved.c_str());
        const wchar_t* unplated = DarkTheme() ? L"_altform-unplated" : L"_altform-lightunplated";
        for (int t : { size, 16, 20, 24, 32 })
            for (const wchar_t* alt : { unplated, L"_altform-unplated", L"" })
            {
                std::wstring c = base + L".targetsize-" + std::to_wstring(t) + alt + ext;
                if (GetFileAttributesW(c.c_str()) != INVALID_FILE_ATTRIBUTES) return c;
            }
        return resolved;
    }

    // When a file was last written (0: not there). An icon kept from it goes when it changes.
    static uint64_t Written(const std::wstring& path)
    {
        WIN32_FILE_ATTRIBUTE_DATA d{};
        if (path.empty() || !GetFileAttributesExW(path.c_str(), GetFileExInfoStandard, &d)) return 0;
        return (uint64_t)d.ftLastWriteTime.dwHighDateTime << 32 | d.ftLastWriteTime.dwLowDateTime;
    }

    struct KeptIcon { mux::Media::ImageSource img; std::wstring file; uint64_t written; };
    static std::map<std::wstring, KeptIcon> g_refIcons;
    static std::map<std::wstring, mux::Media::ImageSource> g_svgIcons;
    void ForgetMenuIcons() { g_refIcons.clear(); g_svgIcons.clear(); }

    // "path,-id" | "path,index" | "path" (.ico) | "@{...}" (indirect) -> image of `size` pixels
    static mux::Media::ImageSource SvgFromFile(const std::wstring& path, int px);
    static mux::Media::ImageSource ImageFromRef(const std::wstring& refIn, int size)
    {
        if (refIn.empty()) return nullptr;
        auto& cache = g_refIcons;
        std::wstring cacheKey = refIn + L"|" + std::to_wstring(size) + (DarkTheme() ? L"|D" : L"|L");
        if (auto it = cache.find(cacheKey); it != cache.end() && it->second.written == Written(it->second.file)) return it->second.img;
        std::wstring from; // the file it is read from
        auto store = [&](mux::Media::ImageSource img) {
            if (cache.size() >= 64) cache.clear();
            cache.insert_or_assign(cacheKey, KeptIcon{ img, from, Written(from) });
            return img;
        };
        std::wstring ref = refIn;
        if (ref[0] == L'@')
        {
            // Packaged apps: "@{PackageFullName?ms-resource://...}" (IAssocHandler adds ",index").
            if (auto c = ref.find_last_of(L','); c != std::wstring::npos && ref.find(L'}', c) == std::wstring::npos && ref.back() != L'}')
                ref.erase(c);
            ref = LoadIndirect(ref);
            from = ref;
            if (IsImageFile(ref)) return store(BitmapFromFile(TargetSizeVariant(ref, size)));
        }
        // "path,index" as an app or its user wrote it: quotes, spaces around it and a comma in the
        // file's name are all fine for Explorer.
        auto plain = [](std::wstring p) {
            p.erase(std::remove(p.begin(), p.end(), L'"'), p.end());
            auto a = p.find_first_not_of(L" \t"), b = p.find_last_not_of(L" \t");
            p = a == std::wstring::npos ? L"" : p.substr(a, b - a + 1);
            wchar_t exp[MAX_PATH * 2]{};
            ExpandEnvironmentStringsW(p.c_str(), exp, ARRAYSIZE(exp));
            return std::wstring(exp);
        };
        int index = 0;
        std::wstring file = plain(ref);
        auto comma = ref.find_last_of(L',');
        if (comma != std::wstring::npos && !PathFileExistsW(file.c_str()))
        {
            std::wstring tail = plain(ref.substr(comma + 1));
            if (!tail.empty() && (iswdigit(tail[0]) || tail[0] == L'-')) { index = _wtoi(tail.c_str()); file = plain(ref.substr(0, comma)); }
        }
        from = file;
        const wchar_t* exp = file.c_str();
        // (Windows makes an icon of a BMP too, its white parts black.)
        if (IsBmp(file)) return store(BitmapFromFile(file));
        HICON icon = nullptr;
        if (SHDefExtractIconW(exp, index, 0, &icon, nullptr, MAKELONG(size, size)) != S_OK || !icon)
        {
            if (icon) { DestroyIcon(icon); icon = nullptr; }
            icon = (HICON)LoadImageW(nullptr, exp, IMAGE_ICON, size, size, LR_LOADFROMFILE);
        }
        if (!icon)
        {
            // No icon in it: a picture, whatever it is called ("Custom Context Menu" takes any file).
            if (_wcsicmp(PathFindExtensionW(exp), L".svg") == 0 && PathFileExistsW(exp)) return store(SvgFromFile(file, size));
            if (IsPicture(file)) return store(BitmapFromFile(file));
            Log(L"no icon in %s", refIn.c_str());
            return nullptr;
        }
        auto img = ImageFromIcon(icon);
        DestroyIcon(icon);
        return store(img);
    }

    // ---- Explorer's own icons ------------------------------------------------------------
    // Explorer draws its verbs with SVGs installed in its package, one per command id and per
    // theme / contrast (menu_policy.json "iconAssets"). We load the installed files at runtime;
    // nothing is copied into Deskboxes.
    // A menu look with a palette of its own (Settings > Look > Menus) has its own theme: Explorer's
    // icons for a dark menu are light ones. -1: Windows' (the app's).
    static int g_themeOverride = -1;
    static bool DarkTheme()
    {
        if (g_themeOverride >= 0) return g_themeOverride == 1;
        return mux::Application::Current().RequestedTheme() == mux::ApplicationTheme::Dark;
    }

    static std::wstring Lower(std::wstring s) { CharLowerBuffW(s.data(), (DWORD)s.size()); return s; }

    static const std::map<std::wstring, std::wstring>& AssetIndex()
    {
        // (One index per theme: a menu look can be of the other one.)
        static std::map<std::wstring, std::wstring> idxs[2];
        static bool dones[2]{};
        const int t = DarkTheme() ? 1 : 0;
        auto& idx = idxs[t];
        if (dones[t]) return idx;
        dones[t] = true;
        const auto& pol = GetPolicy();
        if (pol.iconAssetPackage.empty()) return idx;
        std::wstring root;
        try
        {
            winrt::Windows::Management::Deployment::PackageManager pm;
            auto it = pm.FindPackagesForUser(L"", pol.iconAssetPackage).First();
            if (it.HasCurrent()) root = it.Current().InstalledLocation().Path().c_str();
        }
        catch (winrt::hresult_error const& e) { Log(L"icon assets: package query failed: %s", e.message().c_str()); }
        if (root.empty()) { Log(L"icon assets: package %s not installed; using fallbacks", pol.iconAssetPackage.c_str()); return idx; }
        HIGHCONTRAST hc{ sizeof(hc) };
        SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof(hc), &hc, 0);
        std::wstring sub;
        if (hc.dwFlags & HCF_HIGHCONTRASTON)
        {
            COLORREF w = GetSysColor(COLOR_WINDOW);
            sub = (GetRValue(w) + GetGValue(w) + GetBValue(w)) < 384 ? L"contrast-black" : L"contrast-white";
        }
        else sub = std::wstring(L"contrast-standard\\theme-") + (DarkTheme() ? L"dark" : L"light");
        std::wstring dir = root + L"\\" + pol.iconAssetPath + L"\\" + sub;
        WIN32_FIND_DATAW fd{};
        HANDLE h = FindFirstFileW((dir + L"\\*.svg").c_str(), &fd);
        if (h != INVALID_HANDLE_VALUE)
        {
            do
            {
                std::wstring n = fd.cFileName;
                idx[Lower(n.substr(0, n.size() - 4))] = dir + L"\\" + n;
            } while (FindNextFileW(h, &fd));
            FindClose(h);
        }
        Log(L"icon assets: %zu in %s", idx.size(), dir.c_str());
        return idx;
    }

    static std::wstring AssetPathFor(const std::wstring& id)
    {
        const auto& idx = AssetIndex();
        if (idx.empty() || id.empty()) return {};
        const auto& names = GetPolicy().iconAssetNames;
        std::vector<std::wstring> keys;
        if (auto it = names.find(id); it != names.end()) keys.push_back(it->second);
        keys.push_back(id);
        keys.push_back(L"windows." + id);
        for (auto& k : keys)
            if (auto it = idx.find(Lower(k)); it != idx.end()) return it->second;
        return {};
    }

    // WinUI rasterizes an SVG without anti-aliasing at its own 16 px: hard, binary edges where
    // Explorer's menu has soft ones (compared pixel by pixel, 2026-11-19). Rasterized at 4x and
    // scaled down by the image, the edges come out anti-aliased like Explorer's.
    static std::wstring IconAccent();
    // Explorer's icons draw their accent (the plus of New, ...) in Windows' blue, one literal
    // color per theme: given the accent color instead, as WinUI's own accents are (Accent in
    // light theme, AccentLight2 in dark). High-contrast icons stay as they are.
    static winrt::Windows::Storage::Streams::IRandomAccessStream RecoloredSvg(const std::wstring& path, const std::wstring& accent)
    {
        if (accent.size() != 7 || path.find(L"contrast-standard") == std::wstring::npos) return nullptr;
        HANDLE f = CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING, 0, nullptr);
        if (f == INVALID_HANDLE_VALUE) return nullptr;
        std::string s;
        LARGE_INTEGER size{};
        if (GetFileSizeEx(f, &size) && size.QuadPart > 0 && size.QuadPart < (1 << 20))
        {
            s.resize((size_t)size.QuadPart);
            DWORD got = 0;
            if (!ReadFile(f, s.data(), (DWORD)s.size(), &got, nullptr)) got = 0;
            s.resize(got);
        }
        CloseHandle(f);
        std::string to(accent.begin(), accent.end());
        bool any = false;
        for (const char* blue : { "#0078D4", "#4CC2FF" })
            for (size_t at = 0; (at = s.find(blue, at)) != std::string::npos; at += to.size()) { s.replace(at, 7, to); any = true; }
        if (!any) return nullptr;
        winrt::com_ptr<IStream> ms;
        ms.attach(SHCreateMemStream(reinterpret_cast<const BYTE*>(s.data()), (UINT)s.size()));
        if (!ms) return nullptr;
        winrt::Windows::Storage::Streams::IRandomAccessStream ras{ nullptr };
        if (FAILED(CreateRandomAccessStreamOverStream(ms.get(), BSOS_DEFAULT, winrt::guid_of<winrt::Windows::Storage::Streams::IRandomAccessStream>(), winrt::put_abi(ras)))) return nullptr;
        return ras;
    }

    static mux::Media::ImageSource SvgFromFile(const std::wstring& path, int px)
    {
        auto& cache = g_svgIcons;
        auto accent = IconAccent();
        auto key = path + L"|" + accent + L"|" + std::to_wstring(Written(path));
        if (auto it = cache.find(key); it != cache.end()) return it->second;
        mux::Media::ImageSource result{ nullptr };
        auto ras = RecoloredSvg(path, accent);
        if (!ras) ras = StreamFromFile(path);
        if (ras)
        {
            mux::Media::Imaging::SvgImageSource svg;
            svg.RasterizePixelWidth(px * 4.0);
            svg.RasterizePixelHeight(px * 4.0);
            svg.SetSourceAsync(ras);
            result = svg;
        }
        else Log(L"icon asset unreadable: %s", path.c_str());
        if (cache.size() >= 128) cache.clear();
        cache.insert_or_assign(key, result);
        return result;
    }

    // Icon of the item itself (Explorer shows it on the default verb: folder, exe, shortcut target app, document type).
    static mux::Media::ImageSource ItemIcon(const std::wstring& parsing)
    {
        SHFILEINFOW sfi{};
        PIDLIST_ABSOLUTE pidl = nullptr;
        if (FAILED(SHParseDisplayName(parsing.c_str(), nullptr, &pidl, 0, nullptr))) return nullptr;
        DWORD_PTR ok = SHGetFileInfoW((LPCWSTR)pidl, 0, &sfi, sizeof(sfi), SHGFI_PIDL | SHGFI_ICON | SHGFI_SMALLICON);
        CoTaskMemFree(pidl);
        if (!ok || !sfi.hIcon) return nullptr;
        auto img = ImageFromIcon(sfi.hIcon);
        DestroyIcon(sfi.hIcon);
        return img;
    }

    static mux::Media::ImageSource ImageFromParsingName(const std::wstring& name, int px);

    // Icon on the default verb ("Open"). Explorer shows the default app's icon: Photos for .png,
    // Notepad for .txt, File Explorer's for folders (docs/fidelity/explorer/png.png, txt.png,
    // folder.png). The app comes from the association (ASSOCSTR_APPICONREFERENCE: an AUMID).
    // Without one (.exe, .lnk, Win32 handlers here) the item's own icon is used, which is what
    // the .exe / .lnk / .docx captures show.
    static mux::Media::ImageSource DefaultVerbIcon(const std::wstring& item, int px)
    {
        DWORD attrs = GetFileAttributesW(item.c_str());
        std::wstring assoc = (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY)) ? L"Folder" : PathFindExtensionW(item.c_str());
        if (!assoc.empty())
        {
            wchar_t buf[512]{}; DWORD n = ARRAYSIZE(buf);
            if (SUCCEEDED(AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_APPICONREFERENCE, assoc.c_str(), nullptr, buf, &n)) && *buf)
            {
                std::wstring ref = buf;
                mux::Media::ImageSource img{ nullptr };
                // Observed forms: "@{PackageFullName?ms-resource://...png}" (packaged app), an AUMID,
                // "path,index", and "%1" (Folder: the item's own icon).
                if (ref[0] == L'@' || ref.find(L'\\') != std::wstring::npos)
                    img = ImageFromRef(ref, px);
                else if (ref.find(L'!') != std::wstring::npos)
                    img = ImageFromParsingName(L"shell:AppsFolder\\" + ref, px);
                if (img) return img;
            }
        }
        return ItemIcon(item);
    }

    // ---- Settings > Look > Menus -------------------------------------------------------------
    // What the core sends (MenuLook::wire in crates/core/src/menulook.rs): only what differs from
    // Windows' own menu, so with nothing set nothing here runs. Colors reach the entries through
    // their own Resources, under the keys WinUI's templates look up (its "lightweight styling");
    // the menu's frame through the command bar's own properties.
    struct Look
    {
        bool any = false;
        mux::Media::Brush background{ nullptr };
        mux::Media::SystemBackdrop backdrop{ nullptr };
        std::map<std::wstring, mux::Media::SolidColorBrush> brush; // by role: bg, text, subtext, icon, hover, ...
        int dark = -1;          // the palette's theme (-1: Windows')
        double radius = -1, itemRadius = -1, border = -1, itemHeight = -1, padding = -1, fontSize = -1, opacity = -1;
        std::wstring font;
        std::wstring iconAccent; // "": Windows' accent color; "windows": its blue; "#RRGGBB"
        bool blur = true, shadow = true, icons = true, instantOpen = true;
        MenuGlassNumbers glass;
        winrt::Windows::UI::Color glassColor{ 0, 0, 0, 0 }; // the palette's, over the glass
        mux::Media::Brush rim{ nullptr }; // the light on the edge of glass, in place of an outline
        mux::Media::Brush Of(const wchar_t* role) const
        {
            if (rim && std::wstring_view(role) == L"border") return rim;
            auto it = brush.find(role);
            return it == brush.end() ? mux::Media::Brush{ nullptr } : mux::Media::Brush(it->second);
        }
        // Falls back to another role (the highlight's text to the text, ...).
        mux::Media::Brush Of(const wchar_t* role, const wchar_t* or_) const { auto b = Of(role); return b ? b : Of(or_); }
    };
    static Look g_look; // the open menu's

    static winrt::Windows::UI::Color HexColor(const std::wstring& h, double alpha = 1.0)
    {
        uint32_t v = (uint32_t)wcstoul(h.c_str() + 1, nullptr, 16);
        return { (uint8_t)std::lround(std::clamp(alpha, 0.0, 1.0) * 255.0), (uint8_t)(v >> 16), (uint8_t)(v >> 8), (uint8_t)v };
    }

    // Keep interactive highlights legible while softening dividers over live glass.
    static void FitContrast(Look& l, bool customSeparator)
    {
        const auto bg = l.brush.find(L"bg");
        const auto text = l.brush.find(L"text");
        for (auto role : { L"hover", L"pressed", L"separator" })
            if (auto it = l.brush.find(role); it != l.brush.end())
            {
                auto c = it->second.Color();
                if (std::wstring_view(role) == L"separator")
                    c = MenuDivider(c, customSeparator || text == l.brush.end() ? c : text->second.Color(), l.blur, l.opacity);
                else if (bg != l.brush.end())
                    c = MenuHighlight(bg->second.Color(), c, l.blur, l.opacity);
                else c.A = MenuAlpha(l.blur, l.opacity, role);
                it->second = mux::Media::SolidColorBrush(c);
            }
    }

    // The design "Glass": its numbers, and what lies on it. Whatever color was chosen for one of its parts stays.
    static void GlassLook(Look& l, winrt::Windows::Data::Json::JsonObject const& g, bool ownSeparator)
    {
        l.glass.any = true;
        l.glass.blur = g.GetNamedNumber(L"blur", l.glass.blur);
        auto row = g.GetNamedArray(L"rows", winrt::Windows::Data::Json::JsonArray());
        for (uint32_t i = 0; i < 12 && i < row.Size(); i++) l.glass.rows[i] = (float)row.GetNumberAt(i);
        std::wstring over = g.GetNamedString(L"over", L"").c_str();
        if (over.size() == 7) l.glassColor = HexColor(over, 0.62);
        const bool dark = l.dark < 0 ? DarkTheme() : l.dark == 1;
        const uint8_t v = dark ? 255 : 0;
        auto put = [&](const wchar_t* role, winrt::Windows::UI::Color const& c) { l.brush.try_emplace(role, mux::Media::SolidColorBrush(c)); };
        put(L"text", { (uint8_t)(dark ? 0xF5 : 0xDC), v, v, v });
        put(L"check", { 0xF0, v, v, v });
        put(L"subtext", { (uint8_t)(dark ? 0x99 : 0x80), v, v, v });
        put(L"disabled", { 0x55, v, v, v });
        // (A palette's line is made for its own background, not for what is behind glass.)
        if (!ownSeparator) l.brush.erase(L"separator");
        put(L"separator", { (uint8_t)(dark ? 0x2E : 0x26), v, v, v });
        // Bright along the top and the bottom, faint at the sides.
        mux::Media::LinearGradientBrush b;
        b.StartPoint({ 0, 0 });
        b.EndPoint({ 0, 1 });
        auto stop = [&](double at, uint8_t a) { mux::Media::GradientStop s; s.Offset(at); s.Color({ a, 255, 255, 255 }); b.GradientStops().Append(s); };
        // The desktop measures the reflection over the same background as the blur.
        const auto top = (uint8_t)std::lround(255 * std::clamp(g.GetNamedNumber(L"rim", dark ? 0.20 : 0.36), 0.0, 1.0));
        stop(0, top); stop(0.06, 0); stop(0.94, 0); stop(1, top);
        l.rim = b;
    }

    static Look ParseLookNow(const std::wstring& json);
    static Look ParseLook(const std::wstring& json)
    {
        Look l;
        if (!Guarded(L"menu look: reading it", [&] { l = ParseLookNow(json); })) l = Look{};
        return l;
    }
    static Look ParseLookNow(const std::wstring& json)
    {
        Look l;
        if (json.empty()) return l;
        winrt::Windows::Data::Json::JsonObject o{ nullptr };
        if (!winrt::Windows::Data::Json::JsonObject::TryParse(json, o) || !o) { Log(L"menu look: unreadable, Windows' own look"); return l; }
        // Motion alone must not opt into custom styling of the WinUI templates.
        l.any = o.Size() > (o.HasKey(L"instantOpen") ? 1u : 0u);
        for (const wchar_t* role : { L"bg", L"text", L"subtext", L"icon", L"hover", L"hoverText", L"pressed", L"border", L"separator", L"check", L"disabled" })
        {
            auto v = o.TryLookup(role);
            if (!v || v.ValueType() != winrt::Windows::Data::Json::JsonValueType::String) continue;
            std::wstring c = v.GetString().c_str();
            if (c.size() == 7 && c[0] == L'#') l.brush.emplace(role, mux::Media::SolidColorBrush(HexColor(c)));
        }
        using JT = winrt::Windows::Data::Json::JsonValueType;
        auto flag = [&](const wchar_t* k, bool d) { auto v = o.TryLookup(k); return v && v.ValueType() == JT::Boolean ? v.GetBoolean() : d; };
        auto num = [&](const wchar_t* k, double& d) { if (auto v = o.TryLookup(k); v && v.ValueType() == JT::Number) d = v.GetNumber(); };
        if (auto v = o.TryLookup(L"dark"); v && v.ValueType() == JT::Boolean) l.dark = v.GetBoolean() ? 1 : 0;
        num(L"radius", l.radius); num(L"itemRadius", l.itemRadius); num(L"borderW", l.border); num(L"itemHeight", l.itemHeight);
        num(L"padding", l.padding); num(L"fontSize", l.fontSize); num(L"opacity", l.opacity);
        if (auto v = o.TryLookup(L"font"); v && v.ValueType() == JT::String) l.font = v.GetString().c_str();
        if (auto v = o.TryLookup(L"iconAccent"); v && v.ValueType() == JT::String) l.iconAccent = v.GetString().c_str();
        l.blur = flag(L"blur", true);
        l.instantOpen = flag(L"instantOpen", true);
        l.shadow = flag(L"shadow", true);
        l.icons = flag(L"icons", true);
        if (auto v = o.TryLookup(L"glass"); v && v.ValueType() == JT::Object) GlassLook(l, v.GetObject(), flag(L"customSeparator", false));
        else FitContrast(l, flag(L"customSeparator", false));
        return l;
    }

    static std::wstring IconAccent()
    {
        auto const& a = g_look.iconAccent;
        if (a == L"windows") return {};
        if (a.size() == 7 && a[0] == L'#') return a;
        std::wstring out;
        Guarded(L"menu icons: the accent color", [&]
        {
            using winrt::Windows::UI::ViewManagement::UIColorType;
            static winrt::Windows::UI::ViewManagement::UISettings ui;
            auto c = ui.GetColorValue(DarkTheme() ? UIColorType::AccentLight2 : UIColorType::Accent);
            wchar_t buf[8];
            swprintf_s(buf, L"#%02X%02X%02X", c.R, c.G, c.B);
            out = buf;
        });
        return out;
    }

    // The popup already has a system backdrop. Keep its blur, but remove both
    // built-in gray layers. The XAML fill supplies the palette tint exactly once.
    struct MenuBackdrop : mux::Media::SystemBackdropT<MenuBackdrop>
    {
        using Target = winrt::Microsoft::UI::Composition::ICompositionSupportsSystemBackdrop;
        using Acrylic = winrt::Microsoft::UI::Composition::SystemBackdrops::DesktopAcrylicController;
        Acrylic controller;

        mux::Media::SolidColorBrush fill;

        explicit MenuBackdrop(mux::Media::SolidColorBrush const& brush) : fill(brush)
        {
            winrt::Microsoft::UI::Composition::SystemBackdrops::SystemBackdropConfiguration config;
            config.IsInputActive(true);
            controller.SetSystemBackdropConfiguration(config);
            controller.FallbackColor(fill.Color());
            controller.TintOpacity(0.0f);
            controller.LuminosityOpacity(0.0f);
        }

        void OnTargetConnected(Target const& target, mux::XamlRoot const&)
        {
            bool connected = false;
            Guarded(L"menu backdrop connection", [&] { connected = controller.AddSystemBackdropTarget(target); });
            if (!connected) Guarded(L"menu backdrop fallback", [&] { fill.Color(controller.FallbackColor()); });
        }

        void OnTargetDisconnected(Target const& target)
        {
            Guarded(L"menu backdrop removal", [&] { controller.RemoveSystemBackdropTarget(target); });
        }
    };

    static mux::Media::Brush LookBackground()
    {
        auto& L = g_look;
        if (L.background) return L.background;
        // Each Glass menu makes its own backdrop to fit the visible rows.
        if (L.glass.any) return L.background = mux::Media::SolidColorBrush(L.glassColor);
        if (L.blur && L.opacity < 0 && !L.brush.contains(L"bg")) return nullptr;
        auto color = DarkTheme() ? winrt::Windows::UI::Color{ 255, 43, 43, 43 }
                                 : winrt::Windows::UI::Color{ 255, 249, 249, 249 };
        if (auto it = L.brush.find(L"bg"); it != L.brush.end()) color = it->second.Color();
        mux::Media::SolidColorBrush fill(color);
        if (L.blur && L.opacity >= 0 && L.opacity < 1)
        {
            Guarded(L"menu look: desktop blur", [&]
            {
                if (!MenuBackdrop::Acrylic::IsSupported()) return;
                L.backdrop = winrt::make<MenuBackdrop>(fill).as<mux::Media::SystemBackdrop>();
                color.A = MenuAlpha(L.blur, L.opacity);
                fill.Color(color);
            });
        }
        L.background = fill;
        return L.background;
    }

    static void PutBrush(mux::ResourceDictionary const& r, std::initializer_list<const wchar_t*> keys, mux::Media::Brush const& b)
    {
        if (!b) return;
        for (auto k : keys) r.Insert(winrt::box_value(k), b);
    }

    // On glass a marked row is the accent color all over: its shortcut and its chevron take the color of its text.
    static mux::Media::Brush OnMarked()
    {
        if (!g_look.glass.any) return nullptr;
        auto b = g_look.Of(L"hoverText", L"text").try_as<mux::Media::SolidColorBrush>();
        if (!b) return nullptr;
        auto c = b.Color();
        c.A = (uint8_t)(c.A * 0.78);
        return mux::Media::SolidColorBrush(c);
    }

    // The keys of an entry of the menu's row and list (CommandBarFlyoutAppBarButtonStyle).
    static void PutButtonBrushes(mux::ResourceDictionary const& r)
    {
        auto& L = g_look;
        auto text = L.Of(L"text"), hoverText = L.Of(L"hoverText", L"text"), hover = L.Of(L"hover"), pressed = L.Of(L"pressed", L"hover");
        auto sub = L.Of(L"subtext"), dis = L.Of(L"disabled");
        PutBrush(r, { L"CommandBarFlyoutAppBarButtonForeground", L"AppBarButtonForeground", L"CommandBarFlyoutForeground" }, text);
        PutBrush(r, { L"CommandBarFlyoutAppBarButtonForegroundPointerOver", L"CommandBarFlyoutAppBarButtonForegroundPressed", L"AppBarButtonForegroundPointerOver", L"AppBarButtonForegroundPressed" }, hoverText);
        PutBrush(r, { L"CommandBarFlyoutAppBarButtonBackgroundPointerOver", L"AppBarButtonBackgroundPointerOver" }, hover);
        PutBrush(r, { L"CommandBarFlyoutAppBarButtonBackgroundPressed", L"AppBarButtonBackgroundPressed" }, pressed);
        // (Each key once: a second value for one makes WinUI reject the rest of the styling.)
        auto marked = OnMarked();
        PutBrush(r, { L"CommandBarFlyoutAppBarButtonKeyboardTextLabelForeground", L"CommandBarFlyoutAppBarButtonSubItemChevronForeground", L"AppBarButtonKeyboardAcceleratorTextForeground", L"AppBarButtonSubItemChevronForeground" }, sub);
        PutBrush(r, { L"CommandBarFlyoutAppBarButtonKeyboardTextLabelForegroundPointerOver", L"CommandBarFlyoutAppBarButtonKeyboardTextLabelForegroundPressed", L"CommandBarFlyoutAppBarButtonSubItemChevronPointerOverForeground",
                      L"CommandBarFlyoutAppBarButtonSubItemChevronPressedForeground", L"CommandBarFlyoutAppBarButtonSubItemChevronSubMenuOpenedForeground", L"AppBarButtonKeyboardAcceleratorTextForegroundPointerOver", L"AppBarButtonKeyboardAcceleratorTextForegroundPressed" }, marked ? marked : sub);
        PutBrush(r, { L"CommandBarFlyoutAppBarButtonForegroundDisabled", L"CommandBarFlyoutAppBarButtonSubItemChevronDisabledForeground", L"AppBarButtonForegroundDisabled",
                      L"AppBarButtonKeyboardAcceleratorTextForegroundDisabled" }, dis);
        PutBrush(r, { L"AppBarSeparatorForeground" }, L.Of(L"separator"));
    }

    // The keys of a submenu's entries (MenuFlyoutItem, MenuFlyoutSubItem, ToggleMenuFlyoutItem).
    static void PutItemBrushes(mux::ResourceDictionary const& r, bool radio)
    {
        auto& L = g_look;
        auto text = L.Of(L"text"), hoverText = L.Of(L"hoverText", L"text"), hover = L.Of(L"hover"), pressed = L.Of(L"pressed", L"hover");
        auto sub = L.Of(L"subtext"), dis = L.Of(L"disabled"), check = L.Of(L"check");
        PutBrush(r, { L"MenuFlyoutItemForeground", L"MenuFlyoutSubItemForeground", L"ToggleMenuFlyoutItemForeground" }, text);
        PutBrush(r, { L"MenuFlyoutItemForegroundPointerOver", L"MenuFlyoutItemForegroundPressed", L"MenuFlyoutSubItemForegroundPointerOver", L"MenuFlyoutSubItemForegroundPressed",
                      L"MenuFlyoutSubItemForegroundSubMenuOpened", L"ToggleMenuFlyoutItemForegroundPointerOver", L"ToggleMenuFlyoutItemForegroundPressed" }, hoverText);
        PutBrush(r, { L"MenuFlyoutItemBackgroundPointerOver", L"MenuFlyoutSubItemBackgroundPointerOver", L"MenuFlyoutSubItemBackgroundSubMenuOpened", L"ToggleMenuFlyoutItemBackgroundPointerOver" }, hover);
        PutBrush(r, { L"MenuFlyoutItemBackgroundPressed", L"MenuFlyoutSubItemBackgroundPressed", L"ToggleMenuFlyoutItemBackgroundPressed" }, pressed);
        auto marked = OnMarked();
        PutBrush(r, { L"MenuFlyoutItemKeyboardAcceleratorTextForeground", L"ToggleMenuFlyoutItemKeyboardAcceleratorTextForeground" }, sub);
        PutBrush(r, { L"MenuFlyoutItemKeyboardAcceleratorTextForegroundPointerOver", L"MenuFlyoutItemKeyboardAcceleratorTextForegroundPressed", L"ToggleMenuFlyoutItemKeyboardAcceleratorTextForegroundPointerOver",
                      L"ToggleMenuFlyoutItemKeyboardAcceleratorTextForegroundPressed" }, marked ? marked : sub);
        // Radio items draw their check with the chevron resource. Inserting a
        // second value for this key makes WinUI reject the rest of the styling.
        PutBrush(r, { L"MenuFlyoutSubItemChevron" }, radio && check ? check : sub);
        PutBrush(r, { L"MenuFlyoutSubItemChevronPointerOver", L"MenuFlyoutSubItemChevronPressed", L"MenuFlyoutSubItemChevronSubMenuOpened" }, marked ? marked : radio && check ? check : sub);
        PutBrush(r, { L"MenuFlyoutItemForegroundDisabled", L"MenuFlyoutSubItemForegroundDisabled", L"ToggleMenuFlyoutItemForegroundDisabled", L"MenuFlyoutItemKeyboardAcceleratorTextForegroundDisabled",
                      L"ToggleMenuFlyoutItemKeyboardAcceleratorTextForegroundDisabled", L"MenuFlyoutSubItemChevronDisabled", L"ToggleMenuFlyoutItemCheckGlyphForegroundDisabled" }, dis);
        PutBrush(r, { L"ToggleMenuFlyoutItemCheckGlyphForeground" }, check);
        PutBrush(r, { L"ToggleMenuFlyoutItemCheckGlyphForegroundPointerOver", L"ToggleMenuFlyoutItemCheckGlyphForegroundPressed" }, marked ? marked : check);
    }

    static void WalkTree(mux::DependencyObject const& o, std::function<void(mux::DependencyObject const&)> const& f)
    {
        if (!o) return;
        f(o);
        // (A popup's content is not among its children: the menu's list is in one.)
        if (auto p = o.try_as<muxc::Primitives::Popup>()) WalkTree(p.Child(), f);
        int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
        for (int i = 0; i < n; i++) WalkTree(mux::Media::VisualTreeHelper::GetChild(o, i), f);
    }

    // Tests (DBX_MENU_TREE=1): what an entry is made of, with its places, in the log.
    static void LogTree(mux::DependencyObject const& o, int depth = 0)
    {
        static const bool on = GetEnvironmentVariableW(L"DBX_MENU_TREE", nullptr, 0) != 0;
        if (!on || !o) return;
        if (auto e = o.try_as<mux::FrameworkElement>())
        {
            auto m = e.Margin();
            Log(L"tree %*s%s '%s' %.1f x %.1f margin %.1f,%.1f,%.1f,%.1f", depth * 2, L"", winrt::get_class_name(o).c_str(), e.Name().c_str(), e.ActualWidth(), e.ActualHeight(), m.Left, m.Top, m.Right, m.Bottom);
        }
        for (int i = 0, n = mux::Media::VisualTreeHelper::GetChildrenCount(o); i < n; i++) LogTree(mux::Media::VisualTreeHelper::GetChild(o, i), depth + 1);
    }

    // An entry's text at the size asked for, centered in the height asked for (its template's
    // label has padding for Windows' 32 px rows).
    static void FitLabels(mux::FrameworkElement const& entry)
    {
        auto& L = g_look;
        WalkTree(entry, [&](mux::DependencyObject const& o)
        {
            auto tb = o.try_as<muxc::TextBlock>();
            if (!tb) return;
            auto name = tb.Name();
            if (name == L"OverflowTextLabel" || name == L"TextBlock")
            {
                if (L.fontSize > 0) { tb.FontSize(L.fontSize); tb.LineHeight(std::round(L.fontSize * 1.43)); }
                if (L.itemHeight > 0) tb.Padding(mux::ThicknessHelper::FromUniformLength(0));
            }
            else if (name == L"KeyboardAcceleratorTextLabel" || name == L"KeyboardAcceleratorTextBlock")
            {
                if (L.fontSize > 0) tb.FontSize((std::max)(9.0, L.fontSize - 2.0));
            }
        });
    }

    // An entry of the row or the list.
    static void LookButtonNow(muxc::AppBarButton const& b, bool inRow);
    // (Nothing of a look may keep a menu from opening.)
    static void LookButton(muxc::AppBarButton const& b, bool inRow)
    {
        if (g_look.any) Guarded(L"menu look: an entry", [&] { LookButtonNow(b, inRow); });
    }
    static void LookButtonNow(muxc::AppBarButton const& b, bool inRow)
    {
        auto& L = g_look;
        PutButtonBrushes(b.Resources());
        // WinUI interpolates RGB even at zero alpha. Its transparent white produces a
        // bright midpoint when fading to a dark palette, so keep the highlight's hue at rest.
        if (auto highlight = L.Of(L"hover", L"pressed").try_as<mux::Media::SolidColorBrush>())
        {
            auto clear = highlight.Color();
            clear.A = 0;
            b.Background(mux::Media::SolidColorBrush(clear));
        }
        if (auto t = L.Of(L"text")) b.Foreground(t);
        if (L.itemRadius >= 0) b.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(L.itemRadius));
        if (!L.font.empty()) b.FontFamily(mux::Media::FontFamily(L.font));
        if (inRow) return;
        if (L.itemHeight > 0 || L.fontSize > 0)
        {
            b.Loaded([](auto&& s, auto&&) { Guarded(L"menu look: an entry", [&] { FitLabels(s.template as<mux::FrameworkElement>()); LogTree(s.template as<mux::DependencyObject>()); }); });
        }
    }

    // Keep the command bar's two measure passes and submenu rows in sync.
    static double ListItemHeight()
    {
        return g_look.itemHeight > 0 ? g_look.itemHeight : 32.0;
    }

    // An entry of a submenu.
    static void LookItemNow(muxc::MenuFlyoutItemBase const& it);
    // A submenu entry's highlight fades in and out as the menu's own entries' do (their
    // template eases the background over 83 ms; a MenuFlyoutItem's switches at once).
    static void EaseHover(muxc::MenuFlyoutItemBase const& it)
    {
        if (it.try_as<muxc::MenuFlyoutSeparator>()) return;
        it.Loaded([](auto&& s, auto&&)
        {
            Guarded(L"menu: a submenu entry's highlight", [&]
            {
                auto c = s.template as<mux::DependencyObject>();
                if (mux::Media::VisualTreeHelper::GetChildrenCount(c) < 1) return;
                LogTree(c);
                auto root = mux::Media::VisualTreeHelper::GetChild(c, 0).try_as<muxc::Panel>();
                if (!root || root.BackgroundTransition()) return;
                mux::BrushTransition t;
                t.Duration(std::chrono::milliseconds(83));
                root.BackgroundTransition(t);
            });
        });
    }
    static mux::Style SubmenuStyle();
    static void LookItem(muxc::MenuFlyoutItemBase const& it)
    {
        Guarded(L"menu: a submenu entry", [&] { EaseHover(it); });
        if (g_look.any) Guarded(L"menu look: a submenu entry", [&] { LookItemNow(it); });
    }
    static void LookItemNow(muxc::MenuFlyoutItemBase const& it)
    {
        auto& L = g_look;
        // Nested MenuFlyoutSubItems create their presenter internally. Apply
        // the same frame once it exists, including the outline and corner radius.
        it.Loaded([](auto&& item, auto&&)
        {
            Guarded(L"submenu presenter", [&]
            {
                for (mux::DependencyObject p = mux::Media::VisualTreeHelper::GetParent(item.template as<mux::DependencyObject>()); p; p = mux::Media::VisualTreeHelper::GetParent(p))
                    if (auto frame = p.try_as<muxc::MenuFlyoutPresenter>())
                    {
                        if (auto style = SubmenuStyle(); style && frame.Style() != style) frame.Style(style);
                        if (!g_look.shadow && frame.Shadow()) frame.Shadow(nullptr);
                        if (g_look.border > 0 || g_look.Of(L"border"))
                        {
                            mux::DependencyObject top = frame;
                            for (auto up = mux::Media::VisualTreeHelper::GetParent(top); up; up = mux::Media::VisualTreeHelper::GetParent(up)) top = up;
                            const auto xaml = frame.XamlRoot();
                            const double px = xaml ? 1.0 / xaml.RasterizationScale() : 1.0;
                            WalkTree(top, [px](mux::DependencyObject const& o)
                            {
                                if (auto glass = o.try_as<muxc::SystemBackdropElement>()) glass.Margin(mux::ThicknessHelper::FromUniformLength(px));
                            });
                        }
                        break;
                    }
            });
        });
        if (auto sep = it.try_as<muxc::MenuFlyoutSeparator>())
        {
            if (auto b = L.Of(L"separator")) sep.Background(b);
            return;
        }
        PutItemBrushes(it.Resources(), !!it.try_as<muxc::RadioMenuFlyoutItem>());
        if (auto highlight = L.Of(L"hover", L"pressed").try_as<mux::Media::SolidColorBrush>())
        {
            auto clear = highlight.Color();
            clear.A = 0;
            it.Background(mux::Media::SolidColorBrush(clear));
        }
        if (auto t = L.Of(L"text")) it.Foreground(t);
        if (L.itemRadius >= 0) it.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(L.itemRadius));
        if (!L.font.empty()) it.FontFamily(mux::Media::FontFamily(L.font));
        if (L.fontSize > 0) it.FontSize(L.fontSize);
        // WinUI's touch padding otherwise makes the submenu taller even
        // when the user has left the main list at the default 32 DIPs.
        it.Height(ListItemHeight());
        it.Padding(mux::ThicknessHelper::FromLengths(11, 0, 11, 0));
        // Its template puts its own padding back (4 above, 5 below) as it opens, and cuts off what a low row has no
        // room for then: the tails of g and p. A line no higher than that room is not cut.
        if (const double left = ListItemHeight() - 13.0; left < 19.0)
            it.Loaded([left](auto&& s, auto&&)
            {
                Guarded(L"menu look: a low submenu entry", [&]
                {
                    WalkTree(s.template as<mux::DependencyObject>(), [&](mux::DependencyObject const& o)
                    {
                        auto t = o.try_as<muxc::TextBlock>();
                        if (!t || (t.Name() != L"TextBlock" && t.Name() != L"KeyboardAcceleratorTextBlock")) return;
                        t.LineStackingStrategy(mux::LineStackingStrategy::BlockLineHeight);
                        t.LineHeight(left);
                    });
                });
            });
    }

    // A submenu's frame (made once per menu: every submenu takes the same).
    static mux::Style g_subStyle{ nullptr };
    static mux::Style SubmenuStyleNow();
    static mux::Style SubmenuStyle()
    {
        if (!g_look.any) return nullptr;
        if (!g_subStyle) Guarded(L"menu look: a submenu's frame", [&] { g_subStyle = SubmenuStyleNow(); });
        return g_subStyle;
    }
    static mux::Style SubmenuStyleNow()
    {
        auto& L = g_look;
        mux::Style st{ winrt::xaml_typename<muxc::MenuFlyoutPresenter>() };
        auto add = [&](mux::DependencyProperty const& p, winrt::Windows::Foundation::IInspectable const& v) { st.Setters().Append(mux::Setter(p, v)); };
        if (auto bg = LookBackground()) add(muxc::Control::BackgroundProperty(), bg);
        if (L.backdrop) add(muxc::MenuFlyoutPresenter::SystemBackdropProperty(), L.backdrop);
        if (auto b = L.Of(L"border")) add(muxc::Control::BorderBrushProperty(), b);
        if (L.border >= 0) add(muxc::Control::BorderThicknessProperty(), winrt::box_value(mux::ThicknessHelper::FromUniformLength(L.border)));
        if (L.radius >= 0) add(muxc::Control::CornerRadiusProperty(), winrt::box_value(mux::CornerRadiusHelper::FromUniformRadius(L.radius)));
        if (L.padding > 0) add(muxc::Control::PaddingProperty(), winrt::box_value(mux::ThicknessHelper::FromUniformLength(1.0 + L.padding)));
        if (auto t = L.Of(L"text")) add(muxc::Control::ForegroundProperty(), t);
        // (Without the blur the background is opaque: the backdrop under it does not show. A
        // setter of null is refused.)
        if (L.dark >= 0) add(mux::FrameworkElement::RequestedThemeProperty(), winrt::box_value(L.dark ? mux::ElementTheme::Dark : mux::ElementTheme::Light));
        return st;
    }

    // The command bar the menu is drawn in: its frame. `early`: before its template is applied,
    // so the keys its template looks up can be set too.
    static void LookBar(muxc::Primitives::CommandBarFlyoutCommandBar const& bar, bool early)
    {
        auto& L = g_look;
        if (!L.any || !bar) return;
        if (early)
        {
            auto r = bar.Resources();
            PutButtonBrushes(r);
            if (L.border >= 0)
            {
                double w = L.border;
                r.Insert(winrt::box_value(L"CommandBarFlyoutBorderThemeThickness"), winrt::box_value(mux::ThicknessHelper::FromUniformLength(w)));
                r.Insert(winrt::box_value(L"CommandBarFlyoutBorderUpThemeThickness"), winrt::box_value(mux::ThicknessHelper::FromLengths(w, w, w, 0)));
                r.Insert(winrt::box_value(L"CommandBarFlyoutBorderDownThemeThickness"), winrt::box_value(mux::ThicknessHelper::FromLengths(w, 0, w, w)));
            }
            if (L.radius >= 0) r.Insert(winrt::box_value(L"OverlayCornerRadius"), winrt::box_value(mux::CornerRadiusHelper::FromUniformRadius(L.radius)));
        }
        if (L.dark >= 0) bar.RequestedTheme(L.dark ? mux::ElementTheme::Dark : mux::ElementTheme::Light);
        if (auto bg = LookBackground()) bar.Background(bg);
        if (L.backdrop) bar.SystemBackdrop(L.backdrop);
        if (auto b = L.Of(L"border")) bar.BorderBrush(b);
        if (L.border >= 0) bar.BorderThickness(mux::ThicknessHelper::FromUniformLength(L.border));
        if (L.radius >= 0) bar.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(L.radius));
        if (auto t = L.Of(L"text")) bar.Foreground(t);
        // (Without the blur the background is opaque, so the backdrop under it does not show. Taking
        // the backdrop away made the window black around the menu's rounded corners.)
    }

    // The command bar in an open popup, or above one of its entries.
    static muxc::Primitives::CommandBarFlyoutCommandBar BarIn(winrt::Windows::Foundation::IInspectable const& o)
    {
        if (!o) return nullptr;
        if (auto bar = o.try_as<muxc::Primitives::CommandBarFlyoutCommandBar>()) return bar;
        if (auto cc = o.try_as<muxc::ContentControl>()) return BarIn(cc.Content());
        return nullptr;
    }

    static muxc::Primitives::CommandBarFlyoutCommandBar BarAbove(mux::DependencyObject p)
    {
        for (; p; p = mux::Media::VisualTreeHelper::GetParent(p))
            if (auto bar = p.try_as<muxc::Primitives::CommandBarFlyoutCommandBar>()) return bar;
        return nullptr;
    }

    static void LookQuickActionsDivider(muxc::Grid const& panel, muxc::CommandBarOverflowPresenter const& list,
                                        mux::Media::Brush const& brush, bool requestedUp)
    {
        // A retry can reach the same row while the overflow is still loading.
        for (auto const& child : panel.Children())
            if (auto part = child.try_as<mux::FrameworkElement>(); part && part.Name() == L"QuickActionsDivider") return;
        muxc::Border divider;
        divider.Name(L"QuickActionsDivider");
        divider.Height(1);
        divider.Background(brush);
        divider.IsHitTestVisible(false);
        muxc::Grid::SetColumnSpan(divider, (std::max)(1, (int)panel.ColumnDefinitions().Size()));
        panel.Children().Append(divider);

        // WinUI can reverse our placement after measuring the overflow. ExpandedUp anchors
        // PrimaryItemsRoot at the bottom, ExpandedDown at the top. Follow that state, including
        // late changes, and start from the full outline each time so neither outer edge is lost.
        auto align = [edge = panel.BorderThickness(), w = g_look.border, requestedUp,
                      line = winrt::make_weak(divider), overflow = winrt::make_weak(list)](muxc::Grid const& row)
        {
            auto d = line.get();
            auto op = overflow.get();
            if (!d || !op) return;
            using A = mux::VerticalAlignment;
            auto at = row.VerticalAlignment();
            bool up = at == A::Bottom || (at != A::Top && requestedUp);
            auto outline = edge;
            if (up) outline.Top = 0;
            else outline.Bottom = 0;
            row.BorderThickness(outline);
            d.VerticalAlignment(up ? A::Top : A::Bottom);
            if (w >= 0) op.BorderThickness(up ? mux::ThicknessHelper::FromLengths(w, w, w, 0) : mux::ThicknessHelper::FromLengths(w, 0, w, w));
        };
        panel.RegisterPropertyChangedCallback(mux::FrameworkElement::VerticalAlignmentProperty(),
            [align](mux::DependencyObject const& sender, mux::DependencyProperty const&)
            {
                Guarded(L"menu divider placement", [&] { align(sender.as<muxc::Grid>()); });
            });
        align(panel);
    }

    // Desktop acrylic has a hard clip. Leave its outer pixel to XAML, which
    // antialiases a Border. Windows supplies a transparent background over
    // its acrylic, so paint that pixel in the acrylic's fallback color.
    static void AcrylicEdge(muxc::Grid const& parent, mux::CornerRadius c, mux::Thickness w, double px)
    {
        for (auto const& child : parent.Children())
            if (auto part = child.try_as<mux::FrameworkElement>(); part && part.Name() == L"AcrylicEdge") return;
        auto ink = parent.ActualTheme() == mux::ElementTheme::Dark ? winrt::Windows::UI::Color{ 255, 44, 44, 44 }
                                                                 : winrt::Windows::UI::Color{ 255, 249, 249, 249 };
        muxc::Border edge;
        edge.Name(L"AcrylicEdge");
        edge.CornerRadius(c);
        edge.UseLayoutRounding(false);
        // Overlap the hard clip by half a pixel along the curve.
        auto width = [px](double v) { return v > 0 ? 1.5 * px : 0.0; };
        edge.BorderThickness(mux::ThicknessHelper::FromLengths(width(w.Left), width(w.Top), width(w.Right), width(w.Bottom)));
        ink.A = 235;
        edge.BorderBrush(mux::Media::SolidColorBrush(ink));
        edge.IsHitTestVisible(false);
        parent.Children().Append(edge);
    }

    // Keep the square background out of the corners. Only the outside
    // corners are round where a quick-actions row joins a list.
    static void CleanCorners(muxc::Primitives::CommandBarFlyoutCommandBar const& bar, muxc::CommandBarOverflowPresenter const& list, bool row)
    {
        muxc::Grid fill{ nullptr }, layout{ nullptr };
        muxc::Border line{ nullptr };
        const auto xaml = bar.XamlRoot();
        const double px = xaml ? 1.0 / xaml.RasterizationScale() : 1.0;
        WalkTree(bar, [&](mux::DependencyObject const& o)
        {
            if (auto g = o.try_as<muxc::Grid>())
            {
                auto name = g.Name();
                const bool under = name == L"OverflowPopupSystemBackdropRoot";
                if (under || (row && name == L"PrimaryItemsSystemBackdropRoot"))
                {
                    // (Not where the list and the quick actions meet: there is no outline.)
                    auto w = under && list ? list.BorderThickness() : mux::ThicknessHelper::FromUniformLength(1);
                    if (!under)
                        if (auto root = mux::Media::VisualTreeHelper::GetParent(g))
                            WalkTree(root, [&](mux::DependencyObject const& c) { if (auto row = c.try_as<muxc::Grid>(); row && row.Name() == L"PrimaryItemsRoot") w = row.BorderThickness(); });
                    auto in = [px](double v) { return v > 0 ? px : 0.0; };
                    g.Margin(mux::ThicknessHelper::FromLengths(in(w.Left), in(w.Top), in(w.Right), in(w.Bottom)));
                    auto c = under && list ? list.CornerRadius() : bar.CornerRadius();
                    if (w.Top <= 0) c.TopLeft = c.TopRight = 0;
                    if (w.Bottom <= 0) c.BottomLeft = c.BottomRight = 0;
                    auto inner = [px](double r) { return (std::max)(r - px, 0.0); };
                    g.CornerRadius({ inner(c.TopLeft), inner(c.TopRight), inner(c.BottomRight), inner(c.BottomLeft) });
                    for (auto p = mux::Media::VisualTreeHelper::GetParent(g); p; p = mux::Media::VisualTreeHelper::GetParent(p))
                    {
                        auto outer = p.try_as<muxc::Grid>();
                        if (outer && (outer.Name() == L"OuterOverflowContentRootV2" || outer.Name() == L"OuterContentRoot"))
                        {
                            outer.CornerRadius(c);
                            if (auto bg = bar.Background().try_as<mux::Media::SolidColorBrush>(); bg && !bg.Color().A && !g_look.background && !g_look.Of(L"border"))
                                AcrylicEdge(outer, c, w, px);
                            break;
                        }
                    }
                }
                else if (name == L"OverflowContentRoot") fill = g;
                else if (name == L"LayoutRoot" && !layout && mux::Media::VisualTreeHelper::GetParent(g) == list) layout = g;
            }
            else if (auto b = o.try_as<muxc::Border>(); b && layout && !line && mux::Media::VisualTreeHelper::GetParent(b) == layout) line = b;
        });
        if (!fill || !line || !fill.Background()) return;
        line.BackgroundSizing(g_look.Of(L"border") ? muxc::BackgroundSizing::InnerBorderEdge : muxc::BackgroundSizing::OuterBorderEdge);
        line.Background(fill.Background());
        fill.Background(nullptr);
        layout.Background(nullptr);
    }

    // WinUI's overflow template caps the list at 480 DIPs. Allow it to fill the work area
    // and let the ScrollViewer's Auto mode scroll only when measured content overflows.
    static bool FinishMenuLayout(muxc::Primitives::CommandBarFlyoutCommandBar const& bar, bool row, bool list, bool up, double listMaxHeight)
    {
        auto& L = g_look;
        auto rowTint = row && L.any ? LookBackground() : nullptr;
        auto divider = row && list ? L.Of(L"separator") : nullptr;
        if (row && list && !divider && (L.border >= 0 || L.Of(L"border")))
        {
            // Use the system divider color for an outline-only customization.
            auto c = DarkTheme() ? winrt::Windows::UI::Color{ 0x15, 255, 255, 255 } : winrt::Windows::UI::Color{ 0x0F, 0, 0, 0 };
            divider = mux::Media::SolidColorBrush(c);
        }
        muxc::Grid primary{ nullptr };
        muxc::CommandBarOverflowPresenter overflow{ nullptr };
        bool rowReady = !rowTint && !divider, listReady = !list;
        WalkTree(bar, [&](mux::DependencyObject const& o)
        {
            // The row backdrop sits in front of ContentRoot.Background. Draw the tint on the
            // primary items instead, above the acrylic as in the overflow popup.
            if (!rowReady)
                if (auto panel = o.try_as<muxc::Grid>(); panel && panel.Name() == L"PrimaryItemsRoot")
                    if (auto root = mux::Media::VisualTreeHelper::GetParent(panel).try_as<muxc::Grid>(); root && root.Name() == L"ContentRoot")
                    {
                        if (rowTint)
                        {
                            panel.Background(rowTint);
                            root.Background(nullptr);
                        }
                        primary = panel;
                        rowReady = true;
                    }
            if (auto op = o.try_as<muxc::CommandBarOverflowPresenter>())
            {
                op.MaxHeight(listMaxHeight);
                overflow = op;
                if (!row && L.border >= 0) op.BorderThickness(mux::ThicknessHelper::FromUniformLength(L.border));
                if (L.padding <= 0) listReady = true;
                else
                    WalkTree(op, [&](mux::DependencyObject const& child)
                    {
                        if (auto items = child.try_as<muxc::ItemsPresenter>(); items && items.Name() == L"ItemsPresenter")
                        {
                            // The presenter draws the outer outline. Inset its entries to keep
                            // the outline flush with the quick-actions bar.
                            items.Margin(mux::ThicknessHelper::FromUniformLength(3.0 + L.padding));
                            listReady = true;
                        }
                    });
            }
            if (!L.shadow)
                if (auto e = o.try_as<mux::UIElement>(); e && e.Shadow()) e.Shadow(nullptr);
        });
        if (divider && primary && overflow) LookQuickActionsDivider(primary, overflow, divider, up);
        // WinUI draws a translucent edge over its own acrylic. Changing only
        // the entries or the opening animation should leave that edge alone.
        const bool customFrame = L.background || L.radius >= 0 || L.border >= 0 || L.Of(L"border");
        if (rowReady && listReady && customFrame) Guarded(L"menu corners", [&] { CleanCorners(bar, overflow, row); });
        if (!L.shadow)
            for (mux::DependencyObject p = mux::Media::VisualTreeHelper::GetParent(bar); p; p = mux::Media::VisualTreeHelper::GetParent(p))
                if (auto e = p.try_as<mux::UIElement>(); e && e.Shadow()) e.Shadow(nullptr);
        return rowReady && listReady;
    }

    // On glass: a thin symbol in the color of its row, for everything that is Windows' or ours. (An app's own entry
    // keeps the app's icon.) 0: none for it.
    static wchar_t SymbolFor(const MenuEntry& e)
    {
        auto at = [](std::wstring const& k) { auto it = kEntrySymbols.find(std::wstring_view(k)); return it == kEntrySymbols.end() ? wchar_t(0) : it->second; };
        if (e.source == Source::Packaged) return 0;
        if (auto s = at(Lower(e.id))) return s;
        if (auto p = AssetPathFor(e.id); !p.empty())
        {
            std::wstring name = PathFindFileNameW(p.c_str());
            name.resize(name.size() - (std::min)(name.size(), wcslen(PathFindExtensionW(name.c_str()))));
            if (auto s = at(Lower(name))) return s;
        }
        if (e.glyph.size() == 1)
            if (auto it = kGlyphSymbols.find(e.glyph[0]); it != kGlyphSymbols.end()) return it->second;
        return 0;
    }

    // `itemPath`: the primary item when `e` is the default verb of an item menu.
    static muxc::IconElement IconFor(const MenuEntry& e, int px, const std::wstring* itemPath = nullptr)
    {
        if (e.color.size() == 7 && e.color[0] == L'#')
        {
            // A color swatch: a filled circle in the color, with a thin ring so very dark or very
            // light colors still show on the menu background.
            auto v = std::wcstoul(e.color.c_str() + 1, nullptr, 16);
            winrt::Windows::UI::Color c{ 255, (uint8_t)(v >> 16), (uint8_t)(v >> 8), (uint8_t)v };
            muxc::FontIcon fi; fi.Glyph(L"\uEA3B"); // StatusCircleInner: filled circle
            fi.Foreground(mux::Media::SolidColorBrush(c));
            return fi;
        }
        if (g_look.glass.any)
            if (auto s = SymbolFor(e))
            {
                static const mux::Media::FontFamily symbols(L"ms-appx:///fonts/DeskboxesSymbols.ttf#Deskboxes Symbols");
                muxc::FontIcon fi;
                fi.FontFamily(symbols);
                fi.FontSize(16);
                fi.Glyph(winrt::hstring(std::wstring_view(&s, 1)));
                return fi;
            }
        mux::Media::ImageSource src{ nullptr };
        // New > Folder: Explorer's context menu shows the folder icon itself (yellow, as on the
        // desktop); its outlined "newfolder" asset belongs to the toolbar.
        if (_wcsicmp(e.id.c_str(), L"NewFolder") == 0)
        {
            SHSTOCKICONINFO sii{ sizeof(sii) };
            if (SUCCEEDED(SHGetStockIconInfo(SIID_FOLDER, SHGSI_ICONLOCATION, &sii)))
                src = ImageFromRef(std::wstring(sii.szPath) + L"," + std::to_wstring(sii.iIcon), px);
        }
        if (!src && itemPath && e.isDefault) src = DefaultVerbIcon(*itemPath, px);
        if (!src && e.source != Source::Packaged)
            if (auto p = AssetPathFor(e.id); !p.empty()) src = SvgFromFile(p, px);
        if (!src && !e.iconRef.empty()) src = ImageFromRef(e.iconRef, px);
        if (!src && e.classicBitmap)
        {
            int w = 0, h = 0;
            auto pixels = DibPixels(e.classicBitmap, w, h);
            src = ToImage(pixels, w, h, false); // menu bitmaps are premultiplied 32bpp already
        }
        if (src)
        {
            muxc::ImageIcon ii; ii.Source(src);
            return ii;
        }
        if (!e.glyph.empty())
        {
            muxc::FontIcon fi; fi.Glyph(e.glyph);
            if (auto b = g_look.Of(L"icon")) fi.Foreground(b);
            return fi;
        }
        return nullptr;
    }

    // Settings > Look > Menus can leave the icons out of the list (a color's swatch stays: it is
    // what the entry picks).
    static bool WantIcon(const MenuEntry& e, bool inRow)
    {
        // (On glass only what is handed on or printed has one, until icons are turned on. Never one of several choices,
        // nor what leads to more of the menu itself.)
        if (g_look.glass.any)
        {
            if (e.color.size() == 7) return true;
            for (auto id : { L"openas", L"Windows.ExtensionsFlyout", L"Windows.CustomizeMenu" })
                if (e.radio || e.checkable || _wcsicmp(e.id.c_str(), id) == 0) return false;
            return g_look.icons || _wcsicmp(e.id.c_str(), L"Windows.ModernShare") == 0 || _wcsicmp(e.id.c_str(), L"print") == 0;
        }
        return inRow || g_look.icons || e.color.size() == 7;
    }

    // ---- view state --------------------------------------------------------------------
    struct GlassMenu;
    struct View
    {
        std::shared_ptr<GlassMenu> glass;  // the menu of the design Glass
        std::shared_ptr<BuiltMenu> m;
        mux::Window window{ nullptr };
        HWND hwnd = nullptr;
        muxc::CommandBarFlyout flyout{ nullptr };
        MenuViewEvents ev;
        std::function<void()> pending;     // the chosen action, run after the flyout closed
        std::wstring invoked;
        std::unique_ptr<NewMenu> newMenu;
        std::vector<OpenWithEntry> openWith;
        int iconPx = 16;
        bool up = false;        // opens above the anchor (MenuPlacement)
        double listMaxHeight = 0; // the work area left for the list, in DIPs
        std::map<const MenuEntry*, std::wstring> keys; // access keys after de-duplication
        bool opened = false;    // the flyout opened (Opened fired)
        bool aborted = false;   // given up on before it opened (see AbortView)
        bool quick = false;     // opened or closed without its animation (a right-click moved it)
        winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer openCheck{ nullptr };
        winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer seenCheck{ nullptr };
        winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer layoutCheck{ nullptr };
        winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer outside{ nullptr };  // see LookOutside
        bool fading = false;    // Glass: what is still seen of it fades out
        int unseen = 0;         // seenCheck ticks that found nothing of it on a screen
        bool closed = false;    // its Closed came
        bool chosen = false;    // an entry was picked (closing)
        bool classic = false;   // "Show more options" was: the classic menu opens once it is closed
        std::function<void(View&)> finish;                    // what Closed does (once)
        winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer closeCheck{ nullptr };
        void* over = nullptr;   // the entry under the pointer, and what a click on it does
        std::function<void()> overAct;
        void* downOver = nullptr; // the one the button went down on
        double t0 = 0, msWindow = 0, msCommands = 0, msLoaded = 0; // phases of opening (logged)
        muxc::Primitives::CommandBarFlyoutCommandBar bar{ nullptr }; // has the menu look (Settings > Look > Menus)
    };
    static std::shared_ptr<View> g_view;
    static void WatchDismiss(bool on);
    // Until when the next menu opens at once, without its animation: a right-click elsewhere
    // closed the open one, and the menu it asks for takes its place, as Explorer's does.
    static double g_quickUntil = 0;

    // A menu that never opened (its flyout failed to show, or ShowAt threw): without this its
    // `done` never came, the host thought a menu was still open and parked every later "show"
    // until the process was replaced (menus dead after turning Deskboxes off and on; 2026-11-23).
    static void DropGlass(View& v);
    static bool FadeGlass(std::shared_ptr<View> const& v, std::function<void()> then);
    static void AbortView(std::shared_ptr<View> const& v, const wchar_t* why)
    {
        if (!v || v->aborted || v->opened) return;
        v->aborted = true;
        Log(L"menu view: %s; giving it up", why);
        WatchDismiss(false);
        auto done = v->ev.done;
        v->ev = {};
        Guarded(L"menu view: hiding it", [&] { if (v->openCheck) v->openCheck.Stop(); if (v->glass) DropGlass(*v); else if (v->flyout) v->flyout.Hide(); });
        Guarded(L"menu view: closing it", [&] { if (v->window) v->window.Close(); });
        v->flyout = nullptr;
        v->window = nullptr;
        v->bar = nullptr;
        if (g_view == v) g_view.reset();
        if (done) done(L"");
    }

    // ---- dismissal ---------------------------------------------------------------------
    // The flyout closes by itself when its window loses the activation. A menu that never got
    // it (a click into another app right after the right-click, before Windows let our window
    // come to the front) never would: it stayed up, half behind that app, and blocked every
    // later menu. So while a menu is open, a press anywhere outside our windows, or another app
    // coming to the front, closes it, as Explorer's menus close.
    static HWINEVENTHOOK g_fgHook = nullptr;

    static bool IsOurs(HWND h)
    {
        DWORD pid = 0;
        if (h) GetWindowThreadProcessId(h, &pid);
        return pid == GetCurrentProcessId();
    }

    // Close the flyout, and see that it does: with a submenu closing at the same time, or its
    // closing animation held up, its Closed did not always come, and what was picked was not done
    // until it was clicked again (a slower PC needed two or three clicks; 2026-11-28).
    static void CloseGlass(std::shared_ptr<View> const& v);
    static void CloseView(std::shared_ptr<View> const& v)
    {
        if (!v || v->closed || v->aborted || !v->flyout) return;
        if (v->glass) { CloseGlass(v); return; }
        if (v->quick)
            try { v->flyout.AreOpenCloseAnimationsEnabled(false); } catch (winrt::hresult_error const&) {}
        try { v->flyout.Hide(); } catch (winrt::hresult_error const&) {}
        // Made way for a right-click elsewhere with nothing picked: ended now, not at its Closed
        // (130-180 ms after Hide even without the animation), which the next menu waits for.
        // (Its window goes on the next dispatcher turn, as from Closed; Closed then finds it
        // closed.)
        if (v->quick && !v->chosen && !v->closed && v->finish)
        {
            auto f = v->finish;
            Guarded(L"menu view: closing it", [&] { f(*v); });
            return;
        }
        if (v->closed || !v->window || v->closeCheck) return;
        v->closeCheck = v->window.DispatcherQueue().CreateTimer();
        v->closeCheck.Interval(std::chrono::milliseconds(120));
        v->closeCheck.IsRepeating(true);
        v->closeCheck.Tick([wv = std::weak_ptr<View>(v), n = 0](auto&& s, auto&&) mutable
        {
            auto v = wv.lock();
            if (!v || v->closed || v->aborted || !v->flyout) { s.Stop(); return; }
            if (++n < 3) { try { v->flyout.Hide(); } catch (winrt::hresult_error const&) {} return; }
            s.Stop();
            Log(L"menu view: still open %d ms after it was closed (chosen: %s); closed by force", n * 120, v->invoked.c_str());
            if (auto f = v->finish) Guarded(L"menu view: closing it", [&] { f(*v); });
        });
        v->closeCheck.Start();
    }

    // Neither the mouse hook nor the news of another window in front comes every time (on one PC a menu stayed for
    // as long as only other apps were clicked). So as long as a menu is open it is looked at, too: a button
    // that went down outside it, another app in front.
    static void OnMouseButton(WPARAM w, POINT pt, void* over);
    static void DismissSoon();
    static void LookOutside(std::shared_ptr<View> const& v)
    {
        static constexpr struct { int key; WPARAM msg; } kButtons[] = { { VK_LBUTTON, WM_LBUTTONDOWN }, { VK_RBUTTON, WM_RBUTTONDOWN }, { VK_MBUTTON, WM_MBUTTONDOWN } };
        // (What is down as it opens is what opened it.)
        struct Seen { bool down[3]{}; HWND front = nullptr; } s;
        for (int i = 0; i < 3; i++) s.down[i] = GetAsyncKeyState(kButtons[i].key) < 0;
        s.front = GetForegroundWindow();
        v->outside = v->window.DispatcherQueue().CreateTimer();
        v->outside.Interval(std::chrono::milliseconds(30));
        v->outside.IsRepeating(true);
        v->outside.Tick([wv = std::weak_ptr<View>(v), s](auto&& t, auto&&) mutable
        {
            auto v = wv.lock();
            if (!v || v->closed || v->aborted || v != g_view) { t.Stop(); return; }
            for (int i = 0; i < 3; i++)
            {
                const bool down = GetAsyncKeyState(kButtons[i].key) < 0;
                if (std::exchange(s.down[i], down) || !down) continue;
                POINT pt{};
                GetCursorPos(&pt);
                if (!IsOurs(WindowFromPoint(pt)))
                {
                    Log(L"menu view: a button went down outside; closed without the hook");
                    OnMouseButton(kButtons[i].msg, pt, nullptr);
                    return;
                }
            }
            HWND front = GetForegroundWindow();
            if (front && front != s.front && !IsOurs(front))
            {
                Log(L"menu view: another app came to the front; closed without being told");
                DismissSoon();
            }
            // (Ours came to the front after it opened: the one that was there before counts again.)
            if (front && IsOurs(front)) s.front = nullptr;
        });
        v->outside.Start();
    }

    static void DismissSoon()
    {
        auto v = g_view;
        if (!v || !v->window) return;
        v->window.DispatcherQueue().TryEnqueue([wv = std::weak_ptr<View>(v)] { CloseView(wv.lock()); });
    }

    // A window of ours holds `pt` (some other process's window, an overlay's, may lie over it).
    static bool InOurs(POINT pt)
    {
        struct Find { POINT pt; bool in = false; } f{ pt };
        EnumThreadWindows(GetCurrentThreadId(), [](HWND h, LPARAM lp) -> BOOL
        {
            auto& f = *reinterpret_cast<Find*>(lp);
            RECT r{};
            if (IsWindowVisible(h) && GetWindowRect(h, &r) && PtInRect(&r, f.pt)) f.in = true;
            return !f.in;
        }, reinterpret_cast<LPARAM>(&f));
        return f.in;
    }

    // The button was let go on the entry it went down on: its Click comes now. If it does not
    // (seen on a slower PC), the entry does what its Click would.
    static void SeeClicked()
    {
        auto v = g_view;
        if (!v || !v->window || v->chosen || !v->over || v->over != v->downOver) return;
        auto t = v->window.DispatcherQueue().CreateTimer();
        t.Interval(std::chrono::milliseconds(90));
        t.IsRepeating(false);
        t.Tick([wv = std::weak_ptr<View>(v), over = v->over, act = v->overAct](auto&& s, auto&&)
        {
            s.Stop();
            auto v = wv.lock();
            if (!v || v != g_view || v->chosen || v->closed || !v->flyout || !act) return;
            wchar_t cls[64]{};
            GetClassNameW(GetForegroundWindow(), cls, 64);
            Log(L"menu view: a click on an entry brought no Click (foreground %s); done all the same", cls);
            (void)over;
            act();
        });
        t.Start();
    }

    // A button went down or up at `pt` (with the pointer on the entry `over`).
    static void OnMouseButton(WPARAM w, POINT pt, void* over)
    {
        if (w == WM_LBUTTONUP) { SeeClicked(); return; }
        auto v = g_view;
        if (v) v->downOver = w == WM_LBUTTONDOWN ? over : nullptr;
        HWND at = WindowFromPoint(pt);
        if (IsOurs(at)) return;
        // (XAML has the pointer on an entry: what is in front there is no window that takes
        // clicks.)
        if (v && over && InOurs(pt))
        {
            wchar_t cls[64]{};
            GetClassNameW(at, cls, 64);
            Log(L"menu view: pressed on an entry under another app's window (%s)", cls);
        }
        else
        {
            // The right button: a menu for where it was pressed follows, in this one's place.
            if (w == WM_RBUTTONDOWN)
            {
                g_quickUntil = NowMs() + 1500;
                if (v) v->quick = true;
            }
            DismissSoon();
        }
    }

    // The mouse hook lives on a thread of its own: Windows waits for the hook with each move of
    // the mouse, and on the window's thread the pointer stood still all over the PC while that
    // thread was busy (a menu being drawn, a submenu's handlers), up to 0.3 s at a time.
    static std::atomic<void*> g_over{ nullptr };   // the entry under the pointer (View::over)
    static winrt::Microsoft::UI::Dispatching::DispatcherQueue g_hookTo{ nullptr };
    static constexpr UINT WM_HOOK = WM_APP + 1;    // wParam: on or off

    static LRESULT CALLBACK DismissMouseProc(int code, WPARAM w, LPARAM l)
    {
        if (code == HC_ACTION && (w == WM_LBUTTONDOWN || w == WM_RBUTTONDOWN || w == WM_MBUTTONDOWN || w == WM_XBUTTONDOWN || w == WM_LBUTTONUP))
            Guarded(L"menu view: the mouse hook", [&]
            {
                POINT pt = reinterpret_cast<MSLLHOOKSTRUCT*>(l)->pt;
                g_hookTo.TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::High,
                    [w, pt, over = g_over.load()] { Guarded(L"menu view: a click", [&] { OnMouseButton(w, pt, over); }); });
            });
        return CallNextHookEx(nullptr, code, w, l);
    }

    static DWORD WINAPI HookMain(void* ready)
    {
        MSG m;
        PeekMessageW(&m, nullptr, 0, 0, PM_NOREMOVE); // (its message queue is there)
        SetEvent(ready);
        HHOOK hook = nullptr;
        while (GetMessageW(&m, nullptr, 0, 0) > 0)
        {
            if (m.hwnd || m.message != WM_HOOK) { DispatchMessageW(&m); continue; }
            if (m.wParam && !hook)
            {
                hook = SetWindowsHookExW(WH_MOUSE_LL, DismissMouseProc, GetModuleHandleW(nullptr), 0);
                if (!hook) Log(L"menu view: no mouse hook (%lu)", GetLastError());
            }
            else if (!m.wParam && hook) { UnhookWindowsHookEx(hook); hook = nullptr; }
        }
        return 0;
    }

    static DWORD HookThread()
    {
        static const DWORD id = []
        {
            DWORD tid = 0;
            HANDLE ready = CreateEventW(nullptr, TRUE, FALSE, nullptr);
            HANDLE t = ready ? CreateThread(nullptr, 0, HookMain, ready, 0, &tid) : nullptr;
            if (t) { WaitForSingleObject(ready, INFINITE); CloseHandle(t); }
            else Log(L"menu view: no thread for the mouse hook (%lu)", GetLastError());
            if (ready) CloseHandle(ready);
            return tid;
        }();
        return id;
    }

    static void CALLBACK DismissForegroundProc(HWINEVENTHOOK, DWORD, HWND h, LONG, LONG, DWORD, DWORD)
    {
        if (h && !IsOurs(h)) DismissSoon();
    }

    static void WatchDismiss(bool on)
    {
        if (on)
        {
            if (!g_hookTo) g_hookTo = winrt::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread();
            g_over = nullptr;
            if (DWORD t = HookThread()) PostThreadMessageW(t, WM_HOOK, TRUE, 0);
            if (!g_fgHook) g_fgHook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, nullptr, DismissForegroundProc, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        }
        else
        {
            if (DWORD t = g_hookTo ? HookThread() : 0) PostThreadMessageW(t, WM_HOOK, FALSE, 0);
            if (g_fgHook) { UnhookWinEvent(g_fgHook); g_fgHook = nullptr; }
        }
    }

    // An open menu that nothing of is on any screen: no window of ours besides the menu's 1x1
    // host is visible, uncloaked, of some size and on a monitor. After a sleep WinUI could open
    // its flyouts (Opened came) in windows that never showed; the host then answered every
    // right-click and nothing appeared until it was ended by hand.
    static bool MenuShowsNothing(View& v)
    {
        struct Find { HWND host; DWORD pid; int seen = 0; std::wstring what; } f{ v.hwnd, GetCurrentProcessId() };
        EnumWindows([](HWND h, LPARAM lp) -> BOOL
        {
            auto& f = *reinterpret_cast<Find*>(lp);
            DWORD pid = 0;
            GetWindowThreadProcessId(h, &pid);
            if (pid != f.pid || h == f.host || !IsWindowVisible(h)) return TRUE;
            BOOL cloaked = FALSE;
            DwmGetWindowAttribute(h, DWMWA_CLOAKED, &cloaked, sizeof(cloaked));
            RECT r{};
            GetWindowRect(h, &r);
            if (cloaked || r.right - r.left < 8 || r.bottom - r.top < 8 || !MonitorFromRect(&r, MONITOR_DEFAULTTONULL)) return TRUE;
            wchar_t cls[96]{};
            GetClassNameW(h, cls, 96);
            ++f.seen;
            if (f.what.empty()) f.what = std::wstring(cls) + L" " + std::to_wstring(r.right - r.left) + L"x" + std::to_wstring(r.bottom - r.top);
            return TRUE;
        }, reinterpret_cast<LPARAM>(&f));
        static bool told = false;
        if (f.seen && !told) { Log(L"menu view: on screen as %s", f.what.c_str()); told = true; }
        return f.seen == 0;
    }

    // Ending WinUI closes the flyout, and its Closed came with the window gone already: closing
    // that one too crashed the host (a menu open as the core ended).
    void EndMenuView()
    {
        WatchDismiss(false);
        auto v = std::exchange(g_view, nullptr);
        if (!v) return;
        v->aborted = true;
        for (auto const& t : { v->openCheck, v->seenCheck, v->layoutCheck, v->closeCheck, v->outside })
            if (t) t.Stop();
    }

    void HideMenuView(bool quick)
    {
        if (quick)
        {
            g_quickUntil = NowMs() + 1500;
            if (g_view) g_view->quick = true;
        }
        if (CloseClassicMenu()) return;
        // One that never opened has no flyout to close (its Closed would never come).
        if (g_view && !g_view->opened) { AbortView(g_view, L"closed before it opened"); return; }
        DismissSoon();
    }

    // Access keys (KeyTips). Explorer numbers keys that occur more than once in one menu, in
    // display order, command row first: Copy "C1" ... Customize menu "C2" (verified in the
    // captures docs/fidelity/explorer/*.png). Unique keys stay single letters.
    static void AssignAccessKeys(const std::vector<MenuEntry*>& order)
    {
        auto v = g_view;
        if (!v) return;
        std::map<std::wstring, int> count, seen;
        for (auto* e : order) if (!e->separator && !e->accessKey.empty()) count[e->accessKey]++;
        for (auto* e : order)
        {
            if (e->separator || e->accessKey.empty()) continue;
            const auto& k = e->accessKey;
            v->keys[e] = count[k] > 1 ? k + std::to_wstring(++seen[k]) : k;
        }
    }
    static std::wstring KeyOf(const MenuEntry* e)
    {
        auto v = g_view;
        if (!v) return {};
        auto it = v->keys.find(e);
        return it == v->keys.end() ? std::wstring() : it->second;
    }

    static void Choose(const std::wstring& id, std::function<void()> action)
    {
        auto v = g_view;
        if (!v || v->chosen || v->closed) return;
        v->chosen = true;
        v->invoked = id;
        v->pending = std::move(action);
        CloseView(v);
    }

    // `act` is what a click on `el` does (its Click handler runs it): kept while the pointer is
    // on it (see SeeClicked).
    static void TrackPointer(mux::UIElement const& el, std::function<void()> act)
    {
        void* key = winrt::get_abi(el);
        el.PointerEntered([key, act](auto&&, auto&&) { if (auto v = g_view) { v->over = key; v->overAct = act; g_over = key; } });
        el.PointerExited([key](auto&&, auto&&) { if (auto v = g_view; v && v->over == key) { v->over = nullptr; v->overAct = nullptr; g_over = nullptr; } });
    }

    static void LaunchUri(const std::wstring& uri)
    {
        SHELLEXECUTEINFOW sei{ sizeof(sei) };
        sei.fMask = SEE_MASK_NOASYNC; sei.lpVerb = L"open"; sei.lpFile = uri.c_str(); sei.nShow = SW_SHOWNORMAL;
        ShellExecuteExW(&sei);
    }

    static void Invoke(MenuEntry* e)
    {
        auto v = g_view;
        if (!v || v->chosen || v->closed) return;
        std::shared_ptr<BuiltMenu> m = v->m;
        HWND owner = ClassicOwner();
        POINT pt = m->req.pt;
        switch (e->source)
        {
        case Source::Classic:
            if (auto cmd = CoreItemCommand(m->req, e->id))
            {
                // In-place rename needs the foreground for its text field.
                if (wcscmp(cmd, L"rename") == 0) AllowSetForegroundWindow(ASFW_ANY);
                Choose(e->id, [ev = v->ev, cmd] { if (ev.command) ev.command(cmd); });
            }
            else
                Choose(e->id, [m, e, owner, pt] { HRESULT hr = InvokeClassic(*m, *e, owner, pt); Log(L"classic %s -> 0x%08X", e->id.c_str(), hr); });
            break;
        case Source::Packaged:
        case Source::CommandStore:
            Choose(e->id, [m, e] { InvokeExplorerCommand(*m, *e); });
            break;
        case Source::Synthetic:
            if (e->id == L"showMoreOptions")
            {
                v->classic = true;
                Choose(e->id, nullptr);
            }
            else // Customize menu / Manage extensions: the Settings page (URI UNVERIFIED)
                Choose(e->id, [] { LaunchUri(GetPolicy().customizeMenuUri); });
            break;
        case Source::Deskboxes:
            // While our window still has the foreground (the click on the entry): let the core take
            // it, so an in-place title edit gets the keyboard once the menu has closed.
            AllowSetForegroundWindow(ASFW_ANY);
            Choose(e->id, [id = e->id, ev = g_view->ev] { if (ev.command) ev.command(id); });
            break;
        }
    }

    // Policy value without indirect-string resolution (ids, URIs).
    static std::wstring PolicyRaw(const wchar_t* key)
    {
        auto& s = GetPolicy().strings;
        auto it = s.find(key);
        return it == s.end() ? std::wstring() : it->second;
    }

    // Group policy "Do not show 'Search the Microsoft Store' in Open with" (NoUseStoreOpenWith).
    static bool StoreOpenWithDisabled()
    {
        for (HKEY root : { HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER })
        {
            DWORD v = 0, sz = sizeof(v);
            if (RegGetValueW(root, L"SOFTWARE\\Policies\\Microsoft\\Windows\\Explorer", L"NoUseStoreOpenWith", RRF_RT_REG_DWORD, nullptr, &v, &sz) == ERROR_SUCCESS && v) return true;
        }
        return false;
    }

    // Icon of any shell item by parsing name (e.g. an app: shell:AppsFolder\<AUMID>).
    static mux::Media::ImageSource ImageFromParsingName(const std::wstring& name, int px)
    {
        winrt::com_ptr<IShellItemImageFactory> f;
        if (FAILED(SHCreateItemFromParsingName(name.c_str(), nullptr, IID_PPV_ARGS(f.put())))) { Log(L"no shell item %s", name.c_str()); return nullptr; }
        HBITMAP bmp = nullptr;
        if (FAILED(f->GetImage({ px, px }, SIIGBF_ICONONLY, &bmp)) || !bmp) return nullptr;
        int w = 0, h = 0;
        auto pixels = DibPixels(bmp, w, h);
        DeleteObject(bmp);
        return ToImage(pixels, w, h, true);
    }

    static void AddItems(muxc::MenuFlyout const& f, std::vector<MenuEntry>& entries);

    // Windows' New submenu lists Folder, Shortcut and the file types without a divider
    // (docs/fidelity/explorer/*.New.png); the classic menu it comes from has one after Shortcut.
    static void DropSeparators(std::vector<MenuEntry>& entries)
    {
        entries.erase(std::remove_if(entries.begin(), entries.end(), [](const MenuEntry& x) { return x.separator; }), entries.end());
    }

    static void FillSubmenu(muxc::MenuFlyout const& f, MenuEntry* e)
    {
        auto v = g_view;
        if (!v || !v->m) return;
        auto& m = *v->m;
        f.Items().Clear();
        const bool openWith = VerbIn(GetPolicy().alwaysSubmenu, e->id) && _wcsicmp(e->id.c_str(), L"openas") == 0;
        const bool shellNew = !m.req.background && _wcsicmp(e->id.c_str(), L"New") == 0 && e->source == Source::Classic;
        if (openWith)
        {
            // Windows' "Open with" (docs/fidelity/explorer/*.openas.png): the recommended
            // handlers sorted by name, "Search the Microsoft Store" with the Store's icon, then
            // "Choose another app" without an icon; no separators. Labels are Windows' own
            // (shell32 string table, menu_policy.json).
            v->openWith = OpenWithHandlers(m);
            std::stable_sort(v->openWith.begin(), v->openWith.end(), [](const OpenWithEntry& x, const OpenWithEntry& y)
            {
                return CompareStringEx(LOCALE_NAME_USER_DEFAULT, LINGUISTIC_IGNORECASE, x.name.c_str(), -1, y.name.c_str(), -1, nullptr, nullptr, 0) == CSTR_LESS_THAN;
            });
            auto mp = v->m; HWND owner = ClassicOwner();
            for (auto& h : v->openWith)
            {
                muxc::MenuFlyoutItem it; it.Text(h.name);
                MenuEntry tmp; tmp.iconRef = h.iconRef;
                if (WantIcon(tmp, false))
                    if (auto ic = IconFor(tmp, v->iconPx)) it.Icon(ic);
                LookItem(it);
                IAssocHandler* hp = h.handler.get();
                it.Click([hp, mp](auto&&, auto&&) { Choose(L"openwith", [hp, mp] { InvokeOpenWith(*mp, hp); }); });
                f.Items().Append(it);
            }
            auto labeled = [&](const wchar_t* key) {
                muxc::MenuFlyoutItem it;
                std::wstring raw = PolicyString(key, L""), ak;
                if (raw.empty()) Log(L"policy string %s unresolved", key);
                it.Text(StripMnemonic(raw, &ak));
                if (!ak.empty()) it.AccessKey(ak);
                LookItem(it);
                return it;
            };
            const wchar_t* ext = m.req.items.empty() ? L"" : PathFindExtensionW(m.req.items.front().c_str());
            if (!StoreOpenWithDisabled() && ext && *ext)
            {
                auto store = labeled(L"openWithStore");
                if (auto img = g_look.icons ? ImageFromParsingName(L"shell:AppsFolder\\" + PolicyRaw(L"openWithStoreApp"), v->iconPx) : nullptr)
                {
                    muxc::ImageIcon ii; ii.Source(img); store.Icon(ii);
                }
                // URI form UNVERIFIED (no capture of the page it opens); see REPORT.md.
                std::wstring uri = PolicyRaw(L"openWithStoreUri");
                if (auto at = uri.find(L"{ext}"); at != std::wstring::npos) uri.replace(at, 5, ext + 1);
                store.Click([uri](auto&&, auto&&) { Choose(L"openwithstore", [uri] { LaunchUri(uri); }); });
                f.Items().Append(store);
            }
            auto other = labeled(L"chooseAnotherApp");
            other.Click([mp, owner](auto&&, auto&&) { Choose(L"openas", [mp, owner] { InvokeClassicVerb(*mp, L"openas", owner, mp->req.pt); }); });
            f.Items().Append(other);
            return;
        }
        if (shellNew)
        {
            v->newMenu = BuildNewMenu(m.siteFolder.get(), v->hwnd);
            DropSeparators(v->newMenu->items);
            AddItems(f, v->newMenu->items);
            return;
        }
        switch (e->source)
        {
        case Source::Classic: LoadClassicSubmenu(m, *e); break;
        case Source::Packaged:
        case Source::CommandStore: LoadChildren(*e, m.items.get(), m.siteFolder.get()); break;
        default: break;
        }
        if (_wcsicmp(e->id.c_str(), L"New") == 0) DropSeparators(e->children);
        AddItems(f, e->children);
    }

    static void AddItems(muxc::MenuFlyout const& f, std::vector<MenuEntry>& entries)
    {
        auto v = g_view;
        if (!v) return;
        std::vector<MenuEntry*> order;
        for (auto& c : entries) order.push_back(&c);
        AssignAccessKeys(order);
        for (auto& c : entries)
        {
            MenuEntry* e = &c;
            if (e->separator) { muxc::MenuFlyoutSeparator sep; LookItem(sep); f.Items().Append(sep); continue; }
            if (e->hasSubmenu)
            {
                // Nested submenus are filled when built (classic: one level; commands: their children).
                muxc::MenuFlyoutSubItem sub; sub.Text(e->text);
                if (!e->id.empty()) mux::Automation::AutomationProperties::SetAutomationId(sub, e->id);
                LookItem(sub);
                // WinUI creates the next presenter internally for a MenuFlyoutSubItem.
                PutBrush(sub.Resources(), { L"MenuFlyoutPresenterBackground" }, LookBackground());
                PutBrush(sub.Resources(), { L"MenuFlyoutPresenterBorderBrush" }, g_look.Of(L"border"));
                if (WantIcon(*e, false))
                    if (auto ic = IconFor(*e, v->iconPx)) sub.Icon(ic);
                if (auto k = KeyOf(e); !k.empty()) sub.AccessKey(k);
                muxc::MenuFlyout tmp;
                FillSubmenu(tmp, e);
                while (tmp.Items().Size()) { auto x = tmp.Items().GetAt(0); tmp.Items().RemoveAt(0); sub.Items().Append(x); }
                f.Items().Append(sub);
                continue;
            }
            // Check marks: radio groups (Sort by, icon size) and toggles (Auto arrange ...).
            muxc::MenuFlyoutItem it{ nullptr };
            if (e->radio) { muxc::RadioMenuFlyoutItem r; r.GroupName(std::to_wstring((uintptr_t)&entries)); r.IsChecked(e->checked); it = r; }
            else if (e->checkable) { muxc::ToggleMenuFlyoutItem t; t.IsChecked(e->checked); it = t; }
            else it = muxc::MenuFlyoutItem();
            it.Text(e->text);
            if (!e->id.empty()) mux::Automation::AutomationProperties::SetAutomationId(it, e->id);
            LookItem(it);
            if (WantIcon(*e, false))
                if (auto ic = IconFor(*e, v->iconPx)) it.Icon(ic);
            if (!e->accel.empty()) it.KeyboardAcceleratorTextOverride(e->accel);
            if (auto k = KeyOf(e); !k.empty()) { it.AccessKey(k); it.KeyTipPlacementMode(mux::Input::KeyTipPlacementMode::Right); }
            it.IsEnabled(!e->disabled);
            // Subcommands of an extension or a classic submenu: invoke through their owner.
            bool newItem = v->newMenu && !v->newMenu->items.empty() && e >= &v->newMenu->items.front() && e <= &v->newMenu->items.back();
            std::function<void()> act;
            if (newItem)
            {
                HWND owner = ClassicOwner();
                act = [e, owner] { auto vv = g_view; if (vv) Choose(L"new", [vv, e, owner] { InvokeNewMenu(*vv->newMenu, *e, owner); }); };
            }
            else
                act = [e] { Invoke(e); };
            it.Click([act](auto&&, auto&&) { act(); });
            TrackPointer(it, act);
            f.Items().Append(it);
        }
    }

    static muxc::AppBarButton MakeButton(MenuEntry* e, bool inRow)
    {
        auto v = g_view;
        muxc::AppBarButton b;
        b.Label(e->text);
        if (!v || !v->m) return b;
        const std::wstring* item = v->m->req.background || v->m->req.items.empty() ? nullptr : &v->m->req.items.front();
        // (What is on says so with a check mark: WinUI's own is only in submenus.)
        if (!inRow && e->checkable && e->checked)
        {
            MenuEntry on;
            on.glyph = L"\uE73E";
            b.Icon(IconFor(on, v->iconPx));
        }
        else if (WantIcon(*e, inRow))
            if (auto ic = IconFor(*e, v->iconPx, item)) b.Icon(ic);
        if (!inRow) b.Height(ListItemHeight());
        LookButton(b, inRow);
        if (!e->accel.empty()) b.KeyboardAcceleratorTextOverride(e->accel);
        if (auto k = KeyOf(e); !k.empty()) b.AccessKey(k);
        mux::Automation::AutomationProperties::SetAutomationId(b, e->id);
        // Explorer: row KeyTips above the buttons (also when the row is at the bottom), list
        // KeyTips at the right edge (docs/fidelity/explorer/desktop_docx.png, folder.png).
        b.KeyTipPlacementMode(inRow ? mux::Input::KeyTipPlacementMode::Top : mux::Input::KeyTipPlacementMode::Right);
        b.IsEnabled(!e->disabled);
        if (e->hasSubmenu)
        {
            muxc::MenuFlyout sub;
            sub.Placement(muxc::Primitives::FlyoutPlacementMode::RightEdgeAlignedTop);
            if (auto st = SubmenuStyle()) sub.MenuFlyoutPresenterStyle(st);
            // The sender, not a captured `sub`: a flyout holding a handler that holds the flyout
            // is a reference cycle, and every menu stayed in memory (2026-11-19).
            sub.Opening([e](auto&& s, auto&&) { auto sub = s.template as<muxc::MenuFlyout>(); if (sub.Items().Size() == 0) FillSubmenu(sub, e); });
            b.Flyout(sub);
        }
        else
        {
            b.Click([e](auto&&, auto&&) { Invoke(e); });
            TrackPointer(b, [e] { Invoke(e); });
        }
        return b;
    }

#include "GlassMenu.h"

    static std::function<muxc::IconElement()> IconMaker(const MenuEntry& e, const std::wstring* item = nullptr)
    {
        auto v = g_view;
        if (!v || !WantIcon(e, false)) return nullptr;
        return [&e, px = v->iconPx, item] { return IconFor(e, px, item); };
    }

    static std::vector<GlassRow> GlassRows(std::vector<MenuEntry>& entries)
    {
        auto v = g_view;
        std::vector<GlassRow> rows;
        if (!v) return rows;
        std::vector<MenuEntry*> order;
        for (auto& c : entries) order.push_back(&c);
        AssignAccessKeys(order);
        const bool fresh = v->newMenu && !v->newMenu->items.empty() && !entries.empty() && &entries.front() == &v->newMenu->items.front();
        for (auto& c : entries)
        {
            MenuEntry* e = &c;
            GlassRow r;
            r.line = e->separator;
            if (r.line) { rows.push_back(std::move(r)); continue; }
            r.text = e->text; r.accel = e->accel; r.id = e->id; r.key = KeyOf(e);
            r.enabled = !e->disabled; r.checked = (e->checkable || e->radio) && e->checked; r.sub = e->hasSubmenu; r.e = e;
            r.icon = IconMaker(*e);
            if (fresh) r.act = [e, owner = ClassicOwner()] { if (auto vv = g_view) Choose(L"new", [vv, e, owner] { InvokeNewMenu(*vv->newMenu, *e, owner); }); };
            else if (!r.sub) r.act = [e] { Invoke(e); };
            rows.push_back(std::move(r));
        }
        return rows;
    }

    // What a submenu holds, as `FillSubmenu` fills Windows' one.
    static std::vector<GlassRow> GlassSub(MenuEntry* e)
    {
        auto v = g_view;
        if (!v || !v->m || !e) return {};
        auto& m = *v->m;
        if (VerbIn(GetPolicy().alwaysSubmenu, e->id) && _wcsicmp(e->id.c_str(), L"openas") == 0)
        {
            std::vector<GlassRow> rows;
            v->openWith = OpenWithHandlers(m);
            std::stable_sort(v->openWith.begin(), v->openWith.end(), [](const OpenWithEntry& x, const OpenWithEntry& y)
            {
                return CompareStringEx(LOCALE_NAME_USER_DEFAULT, LINGUISTIC_IGNORECASE, x.name.c_str(), -1, y.name.c_str(), -1, nullptr, nullptr, 0) == CSTR_LESS_THAN;
            });
            auto mp = v->m;
            HWND owner = ClassicOwner();
            for (auto& h : v->openWith)
            {
                GlassRow r;
                r.text = h.name;
                // (Apps are known by their icons: these always have them.)
                r.icon = [ref = h.iconRef, px = v->iconPx] { MenuEntry app; app.iconRef = ref; return IconFor(app, px); };
                r.act = [hp = h.handler.get(), mp] { Choose(L"openwith", [hp, mp] { InvokeOpenWith(*mp, hp); }); };
                rows.push_back(std::move(r));
            }
            auto line = [&] { if (!rows.empty() && !rows.back().line) { GlassRow l; l.line = true; rows.push_back(std::move(l)); } };
            auto labeled = [&](const wchar_t* key, std::function<void()> act)
            {
                GlassRow r;
                r.text = StripMnemonic(PolicyString(key, L""), &r.key);
                r.act = std::move(act);
                rows.push_back(std::move(r));
            };
            line();
            const wchar_t* ext = m.req.items.empty() ? L"" : PathFindExtensionW(m.req.items.front().c_str());
            if (!StoreOpenWithDisabled() && ext && *ext)
            {
                std::wstring uri = PolicyRaw(L"openWithStoreUri");
                if (auto at = uri.find(L"{ext}"); at != std::wstring::npos) uri.replace(at, 5, ext + 1);
                labeled(L"openWithStore", [uri] { Choose(L"openwithstore", [uri] { LaunchUri(uri); }); });
            }
            labeled(L"chooseAnotherApp", [mp, owner] { Choose(L"openas", [mp, owner] { InvokeClassicVerb(*mp, L"openas", owner, mp->req.pt); }); });
            return rows;
        }
        if (!m.req.background && _wcsicmp(e->id.c_str(), L"New") == 0 && e->source == Source::Classic)
        {
            v->newMenu = BuildNewMenu(m.siteFolder.get(), v->hwnd);
            DropSeparators(v->newMenu->items);
            return GlassRows(v->newMenu->items);
        }
        if (e->children.empty())
            switch (e->source)
            {
            case Source::Classic: LoadClassicSubmenu(m, *e); break;
            case Source::Packaged:
            case Source::CommandStore: LoadChildren(*e, m.items.get(), m.siteFolder.get()); break;
            default: break;
            }
        if (_wcsicmp(e->id.c_str(), L"New") == 0) DropSeparators(e->children);
        return GlassRows(e->children);
    }

    static void DropGlass(View& v)
    {
        if (!v.glass) return;
        if (v.glass->wait) v.glass->wait.Stop();
        v.glass->Drop(0);
    }

    // What is still on the screen of a closed menu fades out: gone after 0.2 s, more than half of that
    // in the first 0.05. A chosen row blinks before that. Clicks go through it. All of this is only to be seen: what was
    // chosen is done already. `then`: it is gone. False: it can't fade.
    static bool FadeGlass(std::shared_ptr<View> const& v, std::function<void()> then)
    {
        struct Fade
        {
            std::vector<HWND> of;
            winrt::event_token frame{};
            double t0 = 0;
            std::shared_ptr<GlassMenu::Level> list;
            int row = -1;
            bool marked = true;
        };
        auto f = std::make_shared<Fade>();
        std::tie(f->list, f->row) = v->glass->Over();
        if (!v->chosen) f->list = nullptr;
        for (auto const& l : v->glass->levels)
        {
            const POINT mid{ (l->px.left + l->px.right) / 2, (l->px.top + l->px.bottom) / 2 };
            struct Find { POINT at; HWND host; std::vector<HWND>& of; } find{ mid, v->hwnd, f->of };
            EnumThreadWindows(GetCurrentThreadId(), [](HWND h, LPARAM lp) -> BOOL
            {
                auto& f = *reinterpret_cast<Find*>(lp);
                wchar_t cls[64]{};
                GetClassNameW(h, cls, 64);
                RECT r{};
                if (h != f.host && IsWindowVisible(h) && wcsstr(cls, L"PopupWindowSiteBridge") && GetWindowRect(h, &r) && PtInRect(&r, f.at) &&
                    std::find(f.of.begin(), f.of.end(), h) == f.of.end()) f.of.push_back(h);
                return TRUE;
            }, reinterpret_cast<LPARAM>(&find));
        }
        if (f->of.empty()) return false;
        for (HWND h : f->of)
        {
            SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) | WS_EX_LAYERED | WS_EX_TRANSPARENT);
            if (!SetLayeredWindowAttributes(h, 0, 255, LWA_ALPHA)) return false;
        }
        f->t0 = NowMs();
        f->frame = mux::Media::CompositionTarget::Rendering([f, v, then](auto&&, auto&&)
        {
            constexpr double kBlink = 45;
            const double t = NowMs() - f->t0;
            if (const bool on = t >= kBlink; f->list && on != f->marked)
            {
                f->marked = on;
                Guarded(L"glass menu: the chosen row", [&] { MarkRow(f->list->rows[f->row], v->glass->m, on); });
            }
            const double left = (std::min)(1.0, 1 - (t - (f->list ? 2 * kBlink : 0)) / 200);
            // (Another menu is open: this one is not to lie over it.)
            if (left > 0 && (!g_view || g_view == v))
            {
                for (HWND h : f->of) SetLayeredWindowAttributes(h, 0, (BYTE)std::lround(255 * left * left), LWA_ALPHA);
                return;
            }
            for (HWND h : f->of) SetLayeredWindowAttributes(h, 0, 0, LWA_ALPHA);
            mux::Media::CompositionTarget::Rendering(f->frame);
            Guarded(L"glass menu: closing it", [&] { DropGlass(*v); });
            then();
        });
        return true;
    }

    static void CloseGlass(std::shared_ptr<View> const& v)
    {
        // (Nothing that is drawn, and no timer, is waited for: a timer of the menu's own was stopped by the pointer
        // moving on, and what was clicked was done at the next click only.)
        auto end = [v]
        {
            if (v->closed) return;
            v->glass->Over();
            // (A right-click elsewhere: the menu it asks for takes this one's place at once.)
            v->fading = !v->quick && !v->classic && winrt::Windows::UI::ViewManagement::UISettings().AnimationsEnabled();
            if (!v->fading) Guarded(L"glass menu: closing it", [&] { DropGlass(*v); });
            if (auto f = v->finish) Guarded(L"menu view: closing it", [&] { f(*v); });
        };
        // (Not inside the row's own Click.)
        if (!v->chosen || !v->window.DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::High, [end] { end(); })) end();
    }

    static void OpenGlass(std::shared_ptr<View> const& v, mux::XamlRoot const& xaml)
    {
        auto g = v->glass = std::make_shared<GlassMenu>();
        g->xaml = xaml;
        const POINT pt = v->m->req.pt;
        MONITORINFO mi{ sizeof(mi) };
        GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mi);
        g->work = mi.rcWork;
        g->scale = xaml.RasterizationScale();
        ClientToScreen(v->hwnd, &g->origin);
        g->Open(GlassRows(v->m->list), pt, pt, -1, false);
        if (v->m->req.keyboard) g->Mark(0, g->Next(*g->levels[0], -1, 1), true);
        // (The keys go to the list from the start, with nothing marked yet.)
        else for (auto& r : g->levels[0]->rows) if (!r.line && r.enabled) { r.el.Focus(mux::FocusState::Programmatic); break; }
        g->Prepare();
#ifdef _DEBUG
        // (tools/checks/glassmenu.py: Refresh is clicked, and the pointer goes on to the next row so many ms later. No
        // pointer reaches a window on a desktop nobody sees.)
        if (wchar_t ms[8]{}; GetEnvironmentVariableW(L"DBX_MENU_CLICK", ms, 8))
        {
            auto soon = [w = std::weak_ptr<GlassMenu>(g)](int ms, auto f)
            {
                auto t = winrt::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread().CreateTimer();
                t.Interval(std::chrono::milliseconds(ms));
                t.IsRepeating(false);
                t.Tick([w, f, t](auto&&, auto&&) { if (auto g = w.lock(); g && !g->over && !g->levels.empty()) f(*g); });
                t.Start();
            };
            soon(300, [soon, ms = _wtoi(ms)](GlassMenu& g)
            {
                int i = 0;
                while (i < (int)g.levels[0]->rows.size() && g.levels[0]->rows[i].text != L"Refresh") i++;
                if (i == (int)g.levels[0]->rows.size()) return;
                g.Point(0, i);
                Log(L"glass menu: clicked for a test");
                g.Act(0, i);
                if (ms >= 0) soon(ms, [i](GlassMenu& g) { g.Point(0, i + 2); });
            });
        }
#endif
    }

    // KeyTips (menu opened from the keyboard), as Explorer shows them: row and list together.
    // The list lives in the CommandBar's overflow presenter, a separate popup; KeyTip display mode
    // only covers the access-key scope that holds focus (the row's popup root), so the row's root
    // is declared a scope and the list's buttons are attached to it with AccessKeyScopeOwner.
    // Runs after the popups are in the tree (XamlRoot is null while Opened is raised).
    static void ShowKeyTips(View& v)
    {
        if (v.closed || !v.flyout || v.glass) return;
        mux::DependencyObject rowRoot{ nullptr };
        auto primary = v.flyout.PrimaryCommands();
        auto secondary = v.flyout.SecondaryCommands();
        mux::DependencyObject start = primary.Size() ? primary.GetAt(0).as<mux::DependencyObject>()
                                     : secondary.Size() ? secondary.GetAt(0).as<mux::DependencyObject>() : nullptr;
        for (auto p = start; p; p = mux::Media::VisualTreeHelper::GetParent(p)) rowRoot = p;
        auto owner = rowRoot ? rowRoot.try_as<mux::UIElement>() : nullptr;
        if (!owner) { Log(L"KeyTips: menu not in a live tree; not shown"); return; }
        owner.IsAccessKeyScope(true);
        if (primary.Size())
            for (auto const& c : secondary) c.as<mux::UIElement>().AccessKeyScopeOwner(owner);
        mux::Input::AccessKeyManager::EnterDisplayMode(owner.XamlRoot());
    }

    static bool FinishMenuLayout(View& v)
    {
        if (v.glass) return true;
        auto primary = v.flyout.PrimaryCommands();
        if (!v.bar)
        {
            for (auto const& popup : mux::Media::VisualTreeHelper::GetOpenPopupsForXamlRoot(v.window.Content().XamlRoot()))
                if (auto bar = BarIn(popup.Child())) { v.bar = bar; break; }
            if (!v.bar && primary.Size()) v.bar = BarAbove(primary.GetAt(0).as<mux::DependencyObject>());
            if (!v.bar) return false;
            LookBar(v.bar, false);
        }
        return FinishMenuLayout(v.bar, primary.Size() != 0, v.flyout.SecondaryCommands().Size() != 0, v.up, v.listMaxHeight);
    }

    // Opened can arrive before the overflow and primary-row templates have entered the tree.
    // Keep the timer on the view so the retries survive until both template parts are ready.
    static void FinishMenuLayoutSoon(std::shared_ptr<View> const& v)
    {
        bool ready = false;
        if (!Guarded(L"menu layout", [&] { ready = FinishMenuLayout(*v); }) || ready) return;
        v->layoutCheck = v->window.DispatcherQueue().CreateTimer();
        v->layoutCheck.Interval(std::chrono::milliseconds(15));
        v->layoutCheck.IsRepeating(true);
        v->layoutCheck.Tick([weak = std::weak_ptr<View>(v), tries = 0](auto&& timer, auto&&) mutable
        {
            auto v = weak.lock();
            bool ready = false;
            if (!v || v->closed || !v->window || !Guarded(L"menu layout", [&] { ready = FinishMenuLayout(*v); }) || ready)
                timer.Stop();
            else if (++tries >= 24)
            {
                timer.Stop();
                Log(L"menu layout: template parts never became ready");
            }
        });
        v->layoutCheck.Start();
    }

    // Keep the click fixed. A list too tall for either side scrolls on the larger side.
    static muxc::Primitives::FlyoutPlacementMode MenuPlacement(View& v)
    {
        const POINT anchor = v.m->req.pt;
        using P = muxc::Primitives::FlyoutPlacementMode;
        auto& menu = *v.m;
        auto mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
        MONITORINFO mi{ sizeof(mi) };
        if (!GetMonitorInfoW(mon, &mi))
        {
            SystemParametersInfoW(SPI_GETWORKAREA, 0, &mi.rcWork, 0);
        }
        UINT dpi = 96, dpiY = 96;
        if (FAILED(GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &dpi, &dpiY))) dpi = 96;
        const double scale = dpi / 96.0;
        const long margin = MulDiv(8, dpi, 96);
        long top = mi.rcWork.top + margin, bottom = mi.rcWork.bottom - margin;
        const double row = menu.row.empty() ? 0.0 : 60.0;

        double list = 6.0 + 2.0 * (std::max)(0.0, g_look.padding) + 2.0 * (g_look.border < 0 ? 1.0 : g_look.border);
        const double item = ListItemHeight();
        for (auto const& e : menu.list) list += e.separator ? 9.0 : item;
        long height = (long)std::ceil((row + list) * scale);
        long above = anchor.y - top, below = bottom - anchor.y;
        v.up = below < height && (above >= height || above > below);
        v.listMaxHeight = (std::max)(1.0, (v.up ? above : below) / scale - row);

        v.iconPx = MulDiv(16, dpi, 96);
        // Allow for long labels up to the flyout template's maximum width.
        const long left = anchor.x - mi.rcWork.left, space = mi.rcWork.right - anchor.x;
        bool right = space >= 440.0 * scale + margin || space >= left;
        if (v.up) return right ? P::TopEdgeAlignedLeft : P::TopEdgeAlignedRight;
        return right ? P::BottomEdgeAlignedLeft : P::BottomEdgeAlignedRight;
    }

    // Loading is the first point where the template's overflow style is available.
    // Override its 480 DIP cap before measurement. Changing it only after Opened
    // lets WinUI pick the wrong side, then slide the menu as it grows.
    static void SizeMenuBar(muxc::Primitives::CommandBarFlyoutCommandBar const& bar, bool hasRow, double limit)
    {
        // An empty primary bar still reserves a toolbar's height above the pointer.
        // Match the 1 DIP anchor instead, including at the bottom of the work area.
        if (!hasRow) bar.Height(1.0);
        bar.Loading([limit](mux::FrameworkElement const& obj, auto&&)
        {
            Guarded(L"menu: list height", [&]
            {
                auto host = obj.as<muxc::Primitives::CommandBarFlyoutCommandBar>();
                auto base = host.CommandBarOverflowPresenterStyle();
                if (!base) return; // FinishMenuLayout can still set the presenter's limit.
                mux::Style st{ winrt::xaml_typename<muxc::CommandBarOverflowPresenter>() };
                st.BasedOn(base);
                st.Setters().Append(mux::Setter(mux::FrameworkElement::MaxHeightProperty(), winrt::box_value(limit)));
                host.CommandBarOverflowPresenterStyle(st);
            });
        });
    }

    static muxc::AppBarSeparator LookSeparator()
    {
        muxc::AppBarSeparator sep;
        if (auto b = g_look.Of(L"separator")) Guarded(L"menu look: a divider", [&] { sep.Foreground(b); });
        return sep;
    }

    // On glass a menu is one list, in the order of a Mac's: what opens it; deleting it; what it is and what is made of
    // it; copying and sharing; the rest as it comes. Only what Windows has for the item is there, only its place
    // changes.
    static void OrderForGlass(BuiltMenu& m)
    {
        if (!g_look.glass.any || m.row.empty()) return;
        auto place = [](const MenuEntry& e)
        {
            static const std::map<std::wstring, int> known = {
                { L"open", 0 }, { L"openas", 0 }, { L"explore", 0 }, { L"opennewwindow", 0 }, { L"opennewtab", 0 }, { L"dbx.opennewtab", 0 }, { L"edit", 0 }, { L"runas", 0 }, { L"opencontaining", 0 },
                { L"delete", 1 },
                { L"properties", 2 }, { L"rename", 2 }, { L"windows.compressto", 2 }, { L"copyaspath", 2 }, { L"pintohome", 2 }, { L"pintohomefile", 2 }, { L"unpinfromhome", 2 }, { L"pintostartscreen", 2 }, { L"unpinfromstartscreen", 2 },
                { L"cut", 3 }, { L"copy", 3 }, { L"paste", 3 }, { L"sendto", 3 }, { L"windows.modernshare", 4 } };
            auto it = known.find(Lower(e.id));
            return e.isDefault ? 0 : it == known.end() ? -1 : it->second;
        };
        std::vector<MenuEntry> part[5]; // (The last: sharing it, whose icon needs a section of its own.)
        std::vector<std::vector<MenuEntry>> rest(1);
        for (auto* from : { &m.list, &m.row })
            for (auto& e : *from)
            {
                if (e.separator) { if (!rest.back().empty()) rest.emplace_back(); continue; }
                const int p = place(e);
                if (p >= 0) part[p].push_back(std::move(e));
                // (Its neighbors stay its neighbors; before the first of the known ones it is one of them.)
                else if (part[1].empty() && part[2].empty() && part[3].empty() && rest.size() == 1 && rest[0].empty() && !part[0].empty() && e.id.starts_with(L"dbx.")) part[0].push_back(std::move(e));
                else rest.back().push_back(std::move(e));
            }
        // What it is, its name, then the others as they were.
        auto first = [](std::vector<MenuEntry>& v, std::initializer_list<const wchar_t*> ids)
        {
            size_t to = 0;
            for (auto id : ids)
                for (size_t i = to; i < v.size(); i++)
                    if (_wcsicmp(v[i].id.c_str(), id) == 0) { std::rotate(v.begin() + to, v.begin() + i, v.begin() + i + 1); to++; break; }
        };
        first(part[2], { L"properties", L"rename" });
        first(part[3], { L"cut", L"copy", L"paste" });
        m.row.clear();
        m.list.clear();
        auto add = [&](std::vector<MenuEntry>& v)
        {
            if (v.empty()) return;
            if (!m.list.empty()) { MenuEntry line; line.separator = true; m.list.push_back(std::move(line)); }
            for (auto& e : v) m.list.push_back(std::move(e));
        };
        for (auto& v : part) add(v);
        for (auto& v : rest) add(v);
    }

    static void OpenView(std::shared_ptr<View> const& v)
    {
        auto menu = v->m;
        auto t0 = NowMs();
        v->t0 = t0;
        // Settings > Look > Menus (nothing at all for Windows' own look).
        g_look = ParseLook(menu->req.look);
        g_subStyle = nullptr;
        g_themeOverride = g_look.dark;
        OrderForGlass(*menu);

        // Host window: a 1x1 context-menu window at the anchor point, fully transparent.
        v->window = mux::Window();
        muxc::Grid root;
        // The flyout's target: a 1x1 element at the window's top-left (the window itself is
        // clamped larger than 1x1, and a placement below it opened the menu far under the pointer).
        muxc::Border anchor;
        anchor.Width(1);
        anchor.Height(1);
        anchor.HorizontalAlignment(mux::HorizontalAlignment::Left);
        anchor.VerticalAlignment(mux::VerticalAlignment::Top);
        root.Children().Append(anchor);
        if (g_look.dark >= 0) root.RequestedTheme(g_look.dark ? mux::ElementTheme::Dark : mux::ElementTheme::Light);
        if (g_look.any)
        {
            PutBrush(root.Resources(), { L"MenuFlyoutPresenterBackground" }, LookBackground());
            PutBrush(root.Resources(), { L"MenuFlyoutPresenterBorderBrush" }, g_look.Of(L"border"));
        }
        v->window.Content(root);
        auto aw = v->window.AppWindow();
        aw.SetPresenter(winrt::Microsoft::UI::Windowing::OverlappedPresenter::CreateForContextMenu());
        try { aw.IsShownInSwitchers(false); } catch (...) {} // (fails with no taskbar: Explorer restarting)
        v->hwnd = winrt::Microsoft::UI::GetWindowFromWindowId(aw.Id());
        SetWindowLongPtrW(v->hwnd, GWL_EXSTYLE, GetWindowLongPtrW(v->hwnd, GWL_EXSTYLE) | WS_EX_LAYERED | WS_EX_TOOLWINDOW);
        SetLayeredWindowAttributes(v->hwnd, 0, 0, LWA_ALPHA);
        const POINT pt = menu->req.pt;
        auto place = MenuPlacement(*v);
        aw.MoveAndResize({ pt.x, pt.y, 1, 1 });
        v->msWindow = NowMs() - t0;

        // The flyout. (Of Glass, whose menu is its own, only something to ask whether there is one.)
        const bool glass = g_look.glass.any;
        v->flyout = muxc::CommandBarFlyout();
        if (NowMs() < g_quickUntil)
        {
            g_quickUntil = 0;
            v->quick = true;
        }
        // Leave the command bar's template alone. WinUI can still be using its
        // transitions after Loaded and crash when the opening animation completes.
        // WinUI couples opening and closing. Only a replacement menu needs both
        // animations off and the early completion path in CloseView.
        const bool skipOpen = v->quick || g_look.instantOpen;
        const bool restoreClose = skipOpen && !v->quick && v->flyout.AreOpenCloseAnimationsEnabled();
        if (skipOpen) v->flyout.AreOpenCloseAnimationsEnabled(false);
        v->flyout.AlwaysExpanded(true);
        v->flyout.ShouldConstrainToRootBounds(false);
        {
            std::vector<MenuEntry*> order;
            for (auto& e : menu->row) order.push_back(&e);
            for (auto& e : menu->list) order.push_back(&e);
            AssignAccessKeys(order);
        }
        // Explorer separates the row's buttons with AppBarSeparators: its captures show the
        // divider lines and a 65 px button pitch (56 px button + separator) where plain
        // buttons give 60 px; the list then widens to the row (316 px with five buttons).
        for (auto& e : menu->row)
        {
            if (v->flyout.PrimaryCommands().Size()) v->flyout.PrimaryCommands().Append(LookSeparator());
            v->flyout.PrimaryCommands().Append(MakeButton(&e, true));
        }
        if (!glass)
            for (auto& e : menu->list)
            {
                if (e.separator) v->flyout.SecondaryCommands().Append(LookSeparator());
                else v->flyout.SecondaryCommands().Append(MakeButton(&e, false));
            }
        v->msCommands = NowMs() - t0 - v->msWindow;
        // Handlers hold the view weakly: the view holds the flyout and the window, and a strong
        // capture kept every closed menu alive with its XAML tree and shell handlers (the host
        // grew by tens of MB per menu; 2026-11-19).
        std::weak_ptr<View> wv = v;
        auto opened = [wv, t0, restoreClose]
        {
            auto v = wv.lock();
            if (!v || v->aborted) return;
            v->opened = true;
            if (restoreClose && !v->quick)
                v->window.DispatcherQueue().TryEnqueue([wv]
                {
                    if (auto v = wv.lock(); v && !v->quick && !v->closed && v->flyout)
                        v->flyout.AreOpenCloseAnimationsEnabled(true);
                });
            double ms = NowMs() - t0;
            Log(L"menu view opened in %.1f ms (model %.1f ms; window %.1f, commands %.1f, until loaded %.1f)", ms, v->m->msTotal, v->msWindow, v->msCommands, v->msLoaded);
            if (v->ev.opened) v->ev.opened(ms);
            // A moment later: is any of it on a screen (see MenuShowsNothing)? Asked twice, half
            // a second apart: a menu closed with Escape or a click hides its window before its
            // Closed comes, and one check could land in between (a quick Escape recycled the host).
            v->seenCheck = v->window.DispatcherQueue().CreateTimer();
            v->seenCheck.Interval(std::chrono::milliseconds(250));
            v->seenCheck.IsRepeating(false);
            v->seenCheck.Tick([wv = std::weak_ptr<View>(v)](auto&&, auto&&)
            {
                auto v = wv.lock();
                if (!v || v->closed || !v->flyout || !MenuShowsNothing(*v)) return;
                if (++v->unseen < 2)
                {
                    v->seenCheck.Interval(std::chrono::milliseconds(500));
                    v->seenCheck.Start();
                    return;
                }
                Log(L"menu view: opened, but nothing of it is on a screen");
                if (auto nothing = v->ev.nothingShown) { v->ev.nothingShown = nullptr; nothing(); }
                CloseView(v);
            });
            v->seenCheck.Start();
            // Building the menu leaves the wait cursor up (shell handlers set it) until the mouse
            // moves: the menu is ready, so show the arrow now, and let the pointer's window set
            // its own cursor (a move to where it already is).
            SetCursor(LoadCursorW(nullptr, IDC_ARROW));
            POINT cp{};
            if (GetCursorPos(&cp)) SetCursorPos(cp.x, cp.y);
            FinishMenuLayoutSoon(v);
            if (v->m->req.keyboard)
                v->window.DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [v] { ShowKeyTips(*v); });
        };
        if (!glass) v->flyout.Opened([opened](auto&&, auto&&) { opened(); });
        v->finish = [wv](View&)
        {
            auto v = wv.lock();
            if (!v || v->aborted || v->closed) return;
            v->closed = true;
            for (auto const& t : { v->openCheck, v->seenCheck, v->layoutCheck, v->closeCheck, v->outside })
                if (t) t.Stop();
            WatchDismiss(false);
            // (Ours keeps the foreground when the window goes: a classic menu must have it.)
            if (v->classic) SetForegroundWindow(ClassicOwner());
            // (One that fails must not keep `done` from coming: every later menu would wait.)
            if (v->pending) Guarded(L"menu view: what was picked", v->pending);
            auto id = v->invoked;
            auto done = v->ev.done;
            // A keyboard-opened menu put its XamlRoot in access-key display mode: leave it before
            // the window goes. Close the window on the next dispatcher turn, not inside the
            // flyout's own Closed event (the host crashed after closing a keyboard-opened menu
            // when both happened here; 2026-11-19).
            if (v->m->req.keyboard)
            {
                try { mux::Input::AccessKeyManager::ExitDisplayMode(); }
                catch (winrt::hresult_error const& e) { Log(L"KeyTips: ExitDisplayMode failed 0x%08X", (unsigned)e.code().value); }
            }
            auto down = [v]
            {
                // Tear the view down: the window, the flyout and its commands, the shell objects.
                Guarded(L"closing menu window", [&] { if (v->window) v->window.Close(); });
                try
                {
                    if (v->flyout)
                    {
                        v->flyout.PrimaryCommands().Clear();
                        v->flyout.SecondaryCommands().Clear();
                    }
                }
                catch (winrt::hresult_error const&) {}
                v->glass = nullptr;
                v->flyout = nullptr;
                v->window = nullptr;
                v->bar = nullptr;
                v->newMenu.reset();
                v->openWith.clear();
                v->keys.clear();
                v->pending = nullptr;
                v->over = nullptr;
                v->overAct = nullptr;
                if (g_view == v)
                {
                    g_view.reset();
                    g_subStyle = nullptr;
                    g_look = {};
                }
                // "Show more options": from a plain window message, as the menu is tracked in a
                // message loop of its own; this menu counts as open until that one closes.
                if (v->classic)
                {
                    RunFromMessage([m = v->m, ev = v->ev]
                    {
                        std::wstring invoked;
                        Guarded(L"the classic menu", [&]
                        {
                            auto pick = ShowClassicMenu(*m, m->req.pt);
                            if (!pick.command.empty() && ev.command) ev.command(pick.command);
                            invoked = pick.invoked;
                        });
                        if (ev.done) ev.done(invoked);
                    });
                    return;
                }
            };
            // (One of Glass goes once it has faded out: it is closed for all others now.)
            if (!v->fading || !FadeGlass(v, down)) v->window.DispatcherQueue().TryEnqueue(down);
            if (done && !v->classic) done(id);
        };
        v->flyout.Closed([wv](auto&&, auto&&)
        {
            if (auto v = wv.lock(); v && v->finish) v->finish(*v);
        });

        // Show once the root is in the live tree (it has a XamlRoot then); Window.Activated can
        // arrive earlier and ShowAt fails with "This element does not have a XamlRoot".
        bool shown = false;
        root.Loaded([wv, shown, anchor, place, glass, opened](auto&&, auto&&) mutable
        {
            auto v = wv.lock();
            if (shown || !v || v->aborted || (v->ev.cancelled && v->ev.cancelled())) return;
            shown = true;
            v->msLoaded = NowMs() - v->t0;
            if (glass)
            {
                if (Guarded(L"glass menu: opening it", [&] { OpenGlass(v, anchor.XamlRoot()); })) opened();
                else AbortView(v, L"the glass menu could not be made");
                return;
            }
            mux::Controls::Primitives::FlyoutShowOptions o;
            o.Placement(place);
            o.Position(winrt::Windows::Foundation::Point{ 0, 0 });
            o.ShowMode(mux::Controls::Primitives::FlyoutShowMode::Standard);
            try
            {
                v->flyout.ShowAt(anchor, o);
                // Its command bar, before its template is applied: the keys it looks up can be set.
                Guarded(L"menu look: the menu's frame", [&]
                {
                    for (auto const& p : mux::Media::VisualTreeHelper::GetOpenPopupsForXamlRoot(anchor.XamlRoot()))
                        if (auto bar = BarIn(p.Child()))
                        {
                            SizeMenuBar(bar, !v->m->row.empty(), v->listMaxHeight);
                            LookBar(bar, true);
                            v->bar = bar;
                            break;
                        }
                });
            }
            catch (winrt::hresult_error const& e)
            {
                Log(L"menu view: ShowAt failed 0x%08X %s", (unsigned)e.code().value, e.message().c_str());
                AbortView(v, L"ShowAt failed");
            }
        });
        if (v->ev.cancelled && v->ev.cancelled())
        {
            AbortView(v, L"request cancelled");
            return;
        }
        v->window.Activate();
        SetForegroundWindow(v->hwnd);
        WatchDismiss(true);
        LookOutside(v);
        // Not open 2 s after this (the model is built already, so it only has to draw): give up
        // on it, so the next right-click gets a menu. Counted in ticks of this thread, not by the
        // clock: one busy drawing it for that long (a slow PC, cold) is not one that failed.
        v->openCheck = v->window.DispatcherQueue().CreateTimer();
        v->openCheck.Interval(std::chrono::milliseconds(250));
        v->openCheck.IsRepeating(true);
        v->openCheck.Tick([wv, ticks = 0](auto&& s, auto&&) mutable
        {
            auto v = wv.lock();
            if (!v || v->opened || v->aborted) s.Stop();
            else if (++ticks >= 8) AbortView(v, L"not open after 2 s");
        });
        v->openCheck.Start();
    }

    void ShowMenuView(std::shared_ptr<BuiltMenu> menu, MenuViewEvents events)
    {
        auto v = std::make_shared<View>();
        g_view = v;
        v->m = std::move(menu);
        v->ev = std::move(events);
        try { OpenView(v); }
        catch (...)
        {
            // What there is of it goes (the window, the hooks). The caller answers: not `done` too.
            v->ev = {};
            AbortView(v, L"could not be made");
            throw;
        }
    }
}
