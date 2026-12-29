#pragma once
#include <cmath>
#include <dwrite.h>
#include <string>
#pragma comment(lib, "dwrite.lib")

namespace dbx
{
    // White letters on `c`, or black ones where that is too light for them (yellow).
    template<typename Color>
    inline Color InkOn(Color c)
    {
        auto linear = [](double v) { v /= 255; return v <= 0.04045 ? v / 12.92 : std::pow((v + 0.055) / 1.055, 2.4); };
        const double light = 0.2126 * linear(c.R) + 0.7152 * linear(c.G) + 0.0722 * linear(c.B);
        return light > 0.45 ? Color{ 0xE6, 0, 0, 0 } : Color{ 255, 255, 255, 255 };
    }

    // The font of the style Glass: the first of these that is on this PC. Of the menu and its preview in Settings.
    inline std::wstring const& GlassFont()
    {
        static const std::wstring font = []() -> std::wstring
        {
            winrt::com_ptr<IDWriteFactory> f;
            winrt::com_ptr<IDWriteFontCollection> all;
            if (SUCCEEDED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory), reinterpret_cast<IUnknown**>(f.put()))) && SUCCEEDED(f->GetSystemFontCollection(all.put())))
                for (auto n : { L"SF Pro Text", L"SF Pro", L"SF Pro Display", L"Segoe UI Variable Text" })
                {
                    UINT32 i;
                    BOOL there = FALSE;
                    if (SUCCEEDED(all->FindFamilyName(n, &i, &there)) && there) return n;
                }
            return L"Segoe UI";
        }();
        return font;
    }
}
