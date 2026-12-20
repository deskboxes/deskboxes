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
        const double floor = role == L"separator" ? 0.8 : role == L"bg" ? 0.2 : 0.65;
        return static_cast<uint8_t>(std::lround(std::clamp(opacity, floor, 1.0) * 255.0));
    }
}
