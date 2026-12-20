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
        if (!blur || opacity < 0) return 255;
        double alpha = std::clamp(opacity, 0.2, 1.0);
        // A palette line contrasts with its solid fill. On glass its color
        // can be far darker or lighter than the wallpaper showing through.
        if (role == L"separator") alpha = (std::max)(0.2, alpha * alpha);
        else if (role == L"hover" || role == L"pressed") alpha = (std::max)(0.65, alpha);
        return static_cast<uint8_t>(std::lround(alpha * 255.0));
    }
}
