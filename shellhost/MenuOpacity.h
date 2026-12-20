#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <string_view>

namespace dbx
{
    // Shared by the preview, the command row, the list and nested flyouts.
    inline uint8_t MenuAlpha(bool blur, double opacity, std::wstring_view role = L"bg")
    {
        const double tint = !blur || opacity < 0 ? 1.0 : std::clamp(opacity, 0.0, 1.0);
        const double alpha = role == L"separator" ? tint / 2 : tint;
        return static_cast<uint8_t>(std::lround(alpha * 255.0));
    }

    // As the tint fades, move toward the midpoint between the palette line
    // and its text. This lifts dark lines and softens light ones without
    // sampling the wallpaper. A solid menu keeps the palette's exact hue.
    template<typename Color>
    inline Color MenuDivider(Color line, Color text, bool blur, double opacity)
    {
        line.A = MenuAlpha(blur, opacity, L"separator");
        if (!blur || opacity < 0 || opacity >= 1) return line;
        const double mix = (1 - opacity) / 2;
        auto channel = [mix](double a, double b) { return static_cast<uint8_t>(std::lround(std::lerp(a, b, mix))); };
        return { line.A, channel(line.R, text.R), channel(line.G, text.G), channel(line.B, text.B) };
    }

    // On glass, paint the change from the palette background to the highlight.
    // Over the palette itself this reproduces the chosen color. Over wallpaper
    // it lets the background show through the selected row too.
    template<typename Color>
    inline Color MenuHighlight(Color bg, Color fill, bool blur, double opacity)
    {
        if (!blur || opacity < 0 || opacity >= 1) return fill;
        // Increase coverage only as far as needed to keep every channel in gamut.
        auto need = [](double base, double target) {
            return target == base ? 0.0 : (target - base) / (target > base ? 255.0 - base : -base);
        };
        const double alpha = (std::max)({ opacity, need(bg.R, fill.R), need(bg.G, fill.G), need(bg.B, fill.B) });
        if (alpha == 0) return {};
        auto channel = [alpha](double base, double target) {
            return static_cast<uint8_t>(std::lround(std::clamp(base + (target - base) / alpha, 0.0, 255.0)));
        };
        return { static_cast<uint8_t>(std::lround(255 * alpha)), channel(bg.R, fill.R), channel(bg.G, fill.G), channel(bg.B, fill.B) };
    }
}
