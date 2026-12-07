// The Welcome page's animated hero ("Warp"): every feature warps in out of the depth trailing light
// streaks, through a field of stars; the logo slams down, the scene shakes, a flash and a ring in the
// brand colors burst out of it and a dome of light rises behind it. Then the scene stays alive: tiles
// float, the aurora drifts, and the pointer tilts the scene and magnifies the tiles near it (all of it
// as compositor expressions: no lag behind the pointer).
//
// Ported to C++/WinRT from PowerToys' Settings (src/settings-ui/Settings.UI/Controls/WelcomeHero*,
// Copyright (c) Microsoft Corporation, MIT license; see THIRD_PARTY_NOTICES.md): the same layout,
// timeline, colors and pointer math. Settings.cpp makes the page around it (WireHero).
#pragma once
#include <algorithm>
#include <cmath>
#include <map>
#include <optional>
#include <string>
#include <tuple>
#include <vector>
#include <winrt/Windows.Foundation.Numerics.h>
#include <winrt/Microsoft.UI.Composition.h>
#include <winrt/Microsoft.UI.Xaml.Media.h>

namespace whero
{
    using namespace winrt::Windows::Foundation::Numerics;
    namespace wc = winrt::Microsoft::UI::Composition;
    using Color = winrt::Windows::UI::Color;

    // ------------------------------------------------------------ layout (WelcomeHeroLayout)
    constexpr float DefaultHeroHeight = 320.0f;
    constexpr float TileSize = 52.0f;
    constexpr float TileCornerRadius = 12.0f;
    constexpr float IconSize = 30.0f;
    constexpr float LogoSize = 76.0f;
    constexpr float Spacing = 68.0f;
    constexpr float ApexBottomInset = 62.0f;
    constexpr float VisibleOpacityThreshold = 0.5f;
    constexpr int MaxColumns = 16;
    constexpr float HitTolerance = 4.0f;

    // Pointer effects (WelcomeHeroPointerEffects).
    constexpr float MaxMagnification = 1.26f;
    constexpr float MagnifyBoost = MaxMagnification - 1.0f;
    constexpr float MagnifyRadius = 120.0f;
    constexpr float MaxTiltDegrees = 5.0f;
    constexpr float BobAmplitude = 5.0f;

    // The warp (WelcomeHeroWarp).
    constexpr float PerspectiveDistance = 900.0f;
    constexpr float MinPerspectiveDivisor = 0.3f;
    constexpr float BrandSpread = 420.0f;

    struct Slot { int rank, column, row; float2 offset; float distance, opacity; };

    // Tiles dissolve towards the top edge of the hero, which makes the funnel feel endless.
    inline float EdgeOpacity(float y)
    {
        float t = std::clamp((y + TileSize * 0.45f) / (TileSize * 1.2f), 0.0f, 1.0f);
        return t * t * (3.0f - 2.0f * t);
    }

    // The motion applied to the stage, as far as hit testing is concerned.
    struct Motion
    {
        float strength = 0, halfWidth = 0, bob = 0;
        static Motion Live(float heroWidth) { return { 1.0f, std::max(heroWidth / 2.0f, 1.0f), BobAmplitude }; }
    };

    inline float Rad(float deg) { return deg * 3.14159265f / 180.0f; }

    inline float4x4 StageTransform(float funnelCenter)
    {
        float4x4 p = float4x4::identity();
        p.m34 = -1.0f / PerspectiveDistance;
        return make_float4x4_translation(0, funnelCenter, 0) * p * make_float4x4_translation(0, -funnelCenter, 0);
    }

    inline float2 VanishingPoint(float funnelCenter) { return { 0.0f, -funnelCenter }; }

    inline float Magnification(float2 pointer, float2 slot, float strength)
    {
        float d = std::min(length(pointer - slot) / MagnifyRadius, 1.0f);
        float f = 1.0f - d * d;
        return 1.0f + MagnifyBoost * strength * f * f;
    }

    inline std::pair<float, float> Tilt(float2 pointer, float halfWidth, float funnelCenter, float strength)
    {
        float aroundY = strength * MaxTiltDegrees * std::clamp(pointer.x / std::max(halfWidth, 1.0f), -1.0f, 1.0f);
        float aroundX = -strength * MaxTiltDegrees * std::clamp((pointer.y + funnelCenter) / std::max(funnelCenter, 1.0f), -1.0f, 1.0f);
        return { aroundX, aroundY };
    }

    inline float4x4 StageProjection(float aroundX, float aroundY, float funnelCenter)
    {
        auto to = make_float4x4_translation(0, funnelCenter, 0), from = make_float4x4_translation(0, -funnelCenter, 0);
        auto tx = to * make_float4x4_rotation_x(Rad(aroundX)) * from;
        auto ty = to * make_float4x4_rotation_y(Rad(aroundY)) * from;
        return tx * ty * StageTransform(funnelCenter);
    }

    inline float2 Project(float2 point, float4x4 const& m)
    {
        float4 v = transform(float4{ point.x, point.y, 0.0f, 1.0f }, m);
        float w = std::max(v.w, MinPerspectiveDivisor);
        return { v.x / w, v.y / w };
    }

    struct Layout
    {
        float heroHeight = 0, apexY = 0, maxSlotDistance = 0;
        std::vector<Slot> slots;

        explicit Layout(float h = DefaultHeroHeight)
        {
            heroHeight = std::max(h, LogoSize + ApexBottomInset);
            apexY = heroHeight - ApexBottomInset;
            struct C { int column, row; float2 offset; float distance, opacity; };
            std::vector<C> cands;
            for (int column = -MaxColumns; column <= MaxColumns; column++)
            {
                float half = std::abs(column) / 2.0f;
                // (The logo sits at the bottom of the middle column.)
                for (int row = column == 0 ? 1 : 0;; row++)
                {
                    float2 offset{ column * Spacing, -Spacing * (row + half) };
                    float opacity = EdgeOpacity(apexY + offset.y);
                    if (opacity <= 0.05f) break;
                    cands.push_back({ column, row, offset, length(offset), opacity });
                }
            }
            // Clearly visible slots first (closest to the logo first), the faded ones at the top last.
            std::stable_sort(cands.begin(), cands.end(), [](C const& a, C const& b)
                {
                    auto key = [](C const& c) { return std::make_tuple(c.opacity < VisibleOpacityThreshold ? 1 : 0, std::round(c.distance * 100.0f) / 100.0f, std::abs(c.column), c.column); };
                    return key(a) < key(b);
                });
            for (size_t i = 0; i < cands.size(); i++)
            {
                auto const& c = cands[i];
                slots.push_back({ (int)i, c.column, c.row, c.offset, c.distance, c.opacity });
                maxSlotDistance = std::max(maxSlotDistance, c.distance);
            }
        }

        float FunnelCenter() const { return apexY / 2.0f; }

        float4x4 Projection(float2 pointer, Motion m) const
        {
            auto [ax, ay] = Tilt(pointer, m.halfWidth, FunnelCenter(), m.strength);
            return StageProjection(ax, ay, FunnelCenter());
        }

        static bool InsideQuad(float2 p, float2 a, float2 b, float2 c, float2 d)
        {
            auto cross = [](float2 f, float2 t, float2 q) { return (t.x - f.x) * (q.y - f.y) - (t.y - f.y) * (q.x - f.x); };
            float ab = cross(a, b, p), bc = cross(b, c, p), cd = cross(c, d, p), da = cross(d, a, p);
            return (ab >= 0 && bc >= 0 && cd >= 0 && da >= 0) || (ab <= 0 && bc <= 0 && cd <= 0 && da <= 0);
        }

        static bool InSquare(float2 p, float2 center, float half, float bob, float4x4 const& proj)
        {
            // (A tile bobs while idle: the whole range it travels counts.)
            float top = center.y - half + std::min(bob, 0.0f), bottom = center.y + half;
            return InsideQuad(p, Project({ center.x - half, top }, proj), Project({ center.x + half, top }, proj),
                              Project({ center.x + half, bottom }, proj), Project({ center.x - half, bottom }, proj));
        }

        // The slot whose tile is drawn under `p` (from the logo's center), or -1.
        int HitTestSlot(float2 p, int count, Motion m) const
        {
            auto proj = Projection(p, m);
            float half = TileSize / 2.0f + HitTolerance;
            int hit = -1;
            float best = 1e30f;
            for (int i = 0; i < std::min(count, (int)slots.size()); i++)
            {
                auto const& s = slots[i];
                if (s.opacity < 0.35f) continue;
                float scale = Magnification(p, s.offset, m.strength);
                if (!InSquare(p, s.offset, half * scale, -m.bob * scale, proj)) continue;
                // (Magnified neighbors can touch: the closest wins.)
                float d = length_squared(p - Project(s.offset, proj));
                if (d < best) { hit = i; best = d; }
            }
            return hit;
        }

        bool HitTestLogo(float2 p, Motion m) const { return InSquare(p, { 0, 0 }, LogoSize / 2.0f, 0.0f, Projection(p, m)); }

        float2 SlotCenter(int i, float2 pointer, Motion m) const { return Project(slots[i].offset, Projection(pointer, m)); }
    };

    // ------------------------------------------------------------ the warp's geometry
    struct Ray { float length, angle; };

    inline Ray RayOf(float2 p, float funnelCenter)
    {
        float2 v = p - VanishingPoint(funnelCenter);
        return { length(v), std::atan2(v.y, v.x) };
    }

    // Deterministic 0..1 noise: every launch has the same organic jitter.
    inline float Hash(int i)
    {
        float x = std::sin((i + 1) * 12.9898f) * 43758.5453f;
        return x - std::floor(x);
    }

    // ------------------------------------------------------------ colors (WelcomeHeroPalette)
    constexpr Color Argb(uint8_t a, uint8_t r, uint8_t g, uint8_t b) { return Color{ a, r, g, b }; }
    // The brand gradient, left to right (the light streaks, the glows and the ring): Deskboxes'
    // blues, from violet to teal (PowerToys has its own logo's colors here).
    constexpr Color BrandColors[4] = { Argb(0xFF, 0x8B, 0x5C, 0xF6), Argb(0xFF, 0x2F, 0x6B, 0xFF), Argb(0xFF, 0x1E, 0xA7, 0xFF), Argb(0xFF, 0x2D, 0xD4, 0xBF) };

    struct Palette
    {
        Color dome, tileFillTop, tileFillBottom, tileStroke, ghostFill, ghostStroke, aura, flash, starlight;
        float glowAlpha, auroraRestOpacity;
        Color highlightFill, highlightStroke;
        float highlightStrokeThickness;
        bool showEffects;
    };

    inline Palette DarkPalette()
    {
        return { Argb(0xFF, 0x06, 0x15, 0x2E), Argb(0x1C, 0xFF, 0xFF, 0xFF), Argb(0x0C, 0xFF, 0xFF, 0xFF), Argb(0x17, 0xFF, 0xFF, 0xFF),
                 Argb(0x0A, 0xFF, 0xFF, 0xFF), Argb(0x0C, 0xFF, 0xFF, 0xFF), Argb(0x70, 0xE9, 0xDE, 0xC3), Argb(0xFF, 0xFF, 0xF6, 0xE0), Argb(0xFF, 0xFF, 0xFF, 0xFF),
                 0.55f, 0.4f, Argb(0x10, 0xFF, 0xFF, 0xFF), Argb(0x3D, 0xFF, 0xFF, 0xFF), 1.0f, true };
    }

    inline Palette LightPalette()
    {
        return { Argb(0xD8, 0x91, 0xB5, 0xD0), Argb(0xD6, 0xFF, 0xFF, 0xFF), Argb(0xAA, 0xFF, 0xFF, 0xFF), Argb(0x66, 0xFF, 0xFF, 0xFF),
                 Argb(0x4D, 0xFF, 0xFF, 0xFF), Argb(0x33, 0xFF, 0xFF, 0xFF), Argb(0xCC, 0xFF, 0xFF, 0xFF), Argb(0xFF, 0xFF, 0xFF, 0xFF), Argb(0xFF, 0x74, 0x83, 0x9A),
                 0.45f, 0.14f, Argb(0x4D, 0xFF, 0xFF, 0xFF), Argb(0x24, 0x00, 0x00, 0x00), 1.0f, true };
    }

    inline Palette HighContrastPalette(Color text, Color highlight)
    {
        Color none{ 0, 0, 0, 0 };
        return { none, none, none, text, none, none, none, none, none, 0.0f, 0.0f, none, highlight, 2.0f, false };
    }

    inline Color WithAlpha(Color c, float a) { c.A = (uint8_t)std::lround(c.A * std::clamp(a, 0.0f, 1.0f)); return c; }

    // The brand gradient at `x` (from the logo's center): streaks on the left glow orange, on the right blue.
    inline Color BrandColorAt(float x)
    {
        float pos = std::clamp((x + BrandSpread) / (2.0f * BrandSpread), 0.0f, 1.0f) * 3.0f;
        int i = std::min((int)pos, 2);
        float f = pos - i;
        auto m = [f](uint8_t a, uint8_t b) { return (uint8_t)std::lround(a + (b - a) * f); };
        auto a = BrandColors[i], b = BrandColors[i + 1];
        return { 0xFF, m(a.R, b.R), m(a.G, b.G), m(a.B, b.B) };
    }

    struct Star { Ray ray; float startZ, delayMs, durationMs, thickness; std::optional<Color> color; };

    // The stars that rush past while the tools warp in: an elliptical cloud around the vanishing point.
    inline std::vector<Star> MakeStars(int count, float funnelCenter, float warpMs)
    {
        std::vector<Star> out;
        for (int i = 0; i < count; i++)
        {
            float angle = Hash(i + 200) * 6.2831853f;
            float radius = 50.0f + std::pow(Hash(i + 300), 0.7f) * 700.0f;
            float2 pos{ std::cos(angle) * radius, -funnelCenter + std::sin(angle) * radius * 0.6f };
            std::optional<Color> c;
            if (Hash(i + 700) >= 0.3f) c = BrandColors[std::min((int)(Hash(i + 800) * 4), 3)];
            out.push_back({ RayOf(pos, funnelCenter), -(600.0f + Hash(i + 400) * 5400.0f), Hash(i + 500) * 250.0f,
                            warpMs * (0.7f + Hash(i + 600) * 0.4f), (1.0f + Hash(i + 900) * 1.8f) * 2.2f, c });
        }
        return out;
    }

    enum class Playback { Intro, Settle, Static };

    // ------------------------------------------------------------ the scene (WelcomeHeroScene)
    class Scene
    {
    public:
        // Time at which the page text starts to rise (intro), right after the logo has landed.
        static constexpr float FlightMs = 1150, LaunchStaggerMs = 11, SlamStartMs = 780, SlamMs = 240, ImpactMs = SlamStartMs + SlamMs;
        static constexpr float TextRevealStartMs = ImpactMs + 60;

        wc::ContainerVisual Root{ nullptr };
        float2 Apex{};

        Scene(wc::Compositor const& comp, Layout const& layout, std::vector<wc::ICompositionSurface> const& icons, wc::ICompositionSurface const& logo, Palette const& palette)
            : c(comp), L(layout), pal(palette)
        {
            linear = c.CreateLinearEasingFunction();
            easeOutExpo = c.CreateCubicBezierEasingFunction({ 0.16f, 1.0f }, { 0.3f, 1.0f });
            easeOutCubic = c.CreateCubicBezierEasingFunction({ 0.33f, 1.0f }, { 0.68f, 1.0f });
            easeInOutSine = c.CreateCubicBezierEasingFunction({ 0.37f, 0.0f }, { 0.63f, 1.0f });
            easeInQuad = c.CreateCubicBezierEasingFunction({ 0.11f, 0.0f }, { 0.5f, 0.0f });
            // Blasts out of the depth and brakes hard.
            easeWarp = c.CreateCubicBezierEasingFunction({ 0.05f, 0.8f }, { 0.1f, 1.0f });
            easeOutBack = wc::CompositionEasingFunction::CreateBackEasingFunction(c, wc::CompositionEasingFunctionMode::Out, 1.6f);

            interaction = c.CreatePropertySet();
            interaction.InsertScalar(L"Strength", 0.0f);
            interaction.InsertScalar(L"Boost", MagnifyBoost);
            interaction.InsertScalar(L"Radius", MagnifyRadius);
            interaction.InsertScalar(L"MaxTilt", MaxTiltDegrees);
            interaction.InsertScalar(L"HalfWidth", 500.0f);
            interaction.InsertScalar(L"HalfHeight", L.FunnelCenter());
            interaction.InsertScalar(L"CenterY", L.FunnelCenter());

            Root = c.CreateContainerVisual();
            // As wide as the page, under its rounded top-left corner (the window's edge on the
            // right); light may spill below the hero, onto the page.
            clip = c.CreateRectangleClip();
            clip.TopLeftRadius({ CornerRadius, CornerRadius });
            Root.Clip(clip);

            // Everything but the clip shakes when the logo lands.
            shake = c.CreateContainerVisual();
            Root.Children().InsertAtTop(shake);

            // The aurora: the dome of light and the brand colored glows behind everything.
            auroraRig = c.CreateContainerVisual();
            auroraParallax = c.CreateContainerVisual();
            auroraRig.Children().InsertAtTop(auroraParallax);
            shake.Children().InsertAtTop(auroraRig);

            const float domeOffsets[] = { 0.0f, 0.5f, 0.66f, 0.8f, 0.92f, 1.0f };
            domeBrush = c.CreateRadialGradientBrush();
            domeBrush.MappingMode(wc::CompositionMappingMode::Absolute);
            domeBrush.EllipseCenter(DomeCenter());
            domeBrush.EllipseRadius(DomeRadius());
            for (int i = 0; i < 6; i++)
            {
                domeStops.push_back(c.CreateColorGradientStop(domeOffsets[i], WithAlpha(pal.dome, DomeStopAlphas[i])));
                domeBrush.ColorStops().Append(domeStops.back());
            }
            dome = c.CreateSpriteVisual();
            dome.Brush(domeBrush);
            dome.Size({ DomeWidth, L.heroHeight + LightSpill + DomeBleed });
            dome.Offset({ -DomeWidth / 2.0f, -DomeBleed, 0.0f });
            auroraParallax.Children().InsertAtTop(dome);

            const float2 glowAt[] = { { -340, -120 }, { -115, -175 }, { 115, -175 }, { 340, -120 } };
            for (int i = 0; i < 4; i++)
            {
                glows.push_back(MakeGlow(BrandColors[i], pal.glowAlpha, glowAt[i]));
                auroraParallax.Children().InsertAtTop(glows.back().drift);
            }

            {
                auto [s, st] = RadialSprite({ 320, 320 }, pal.flash, { 1.0f, 0.55f, 0.18f, 0.0f }, { 0.0f, 0.25f, 0.6f, 1.0f });
                flash = s;
                flashStops = st;
                flash.Offset({ -160.0f, L.apexY - 160.0f, 0.0f });
                flash.CenterPoint({ 160.0f, 160.0f, 0.0f });
                auroraParallax.Children().InsertAtTop(flash);
            }

            // The stage: the tilting 3D plane that holds the ring, the tiles and the logo.
            stage = c.CreateContainerVisual();
            float fc = L.FunnelCenter();
            stage.TransformMatrix(StageTransform(fc));
            shake.Children().InsertAtTop(stage);

            // Light streaks lie flat on the stage, below the tilt, in a layer centered on the
            // vanishing point. Stars first, so the tile streaks draw on top.
            trails = c.CreateContainerVisual();
            auto vp = VanishingPoint(fc);
            trails.Offset({ vp.x, vp.y, 0.0f });
            trails.IsVisible(false);
            stage.Children().InsertAtTop(trails);

            float warpMs = FlightMs + L.slots.size() * LaunchStaggerMs;
            trailMask = MakeTrailMask();
            {
                auto [b, st] = TrailBrush(pal.starlight);
                starlightBrush = b;
                starlightStops = st;
            }
            stars = MakeStars(StarCount, fc, warpMs);
            for (auto const& s : stars)
            {
                auto t = MakeTrail(s.ray, s.thickness, s.color ? TrailBrushFor(*s.color) : starlightBrush,
                                   L"Peak * Min(1, d.Life * FadeIn) * Pow(1 - d.Life, 1.4) * Clamp((Cull - d.Head) / 40, 0, 1)", StarOpacity);
                t.opacity.SetScalarParameter(L"FadeIn", s.durationMs / StarFadeInMs);
                t.opacity.SetScalarParameter(L"Cull", StarCullDepth);
                starTrails.push_back(t);
            }

            tiltY = c.CreateContainerVisual();
            tiltY.RotationAxis({ 0, 1, 0 });
            tiltY.CenterPoint({ 0, -fc, 0 });
            stage.Children().InsertAtTop(tiltY);
            tiltX = c.CreateContainerVisual();
            tiltX.RotationAxis({ 1, 0, 0 });
            tiltX.CenterPoint({ 0, -fc, 0 });
            tiltY.Children().InsertAtTop(tiltX);

            // The shockwave ring, behind the tiles.
            float ext = (L.maxSlotDistance + 160.0f) * 2.0f;
            auto ringBrush = c.CreateLinearGradientBrush();
            ringBrush.MappingMode(wc::CompositionMappingMode::Absolute);
            ringBrush.StartPoint({ ext / 2.0f - 420.0f, 0.0f });
            ringBrush.EndPoint({ ext / 2.0f + 420.0f, 0.0f });
            for (int i = 0; i < 4; i++) ringBrush.ColorStops().Append(c.CreateColorGradientStop(i / 3.0f, BrandColors[i]));
            ringGeometry = c.CreateEllipseGeometry();
            ringGeometry.Center({ ext / 2.0f, ext / 2.0f });
            ringGeometry.Radius({ LogoSize / 2.0f, LogoSize / 2.0f });
            ringShape = c.CreateSpriteShape(ringGeometry);
            ringShape.StrokeBrush(ringBrush);
            ringShape.StrokeThickness(0.0f);
            ring = c.CreateShapeVisual();
            ring.Size({ ext, ext });
            ring.Offset({ -ext / 2.0f, -ext / 2.0f, 0.0f });
            ring.Opacity(0.0f);
            ring.Clip(c.CreateInsetClip(0.0f, 0.0f, 0.0f, ext / 2.0f - (L.heroHeight - L.apexY)));
            ring.Shapes().Append(ringShape);
            tiltX.Children().InsertAtTop(ring);

            // Shared tile brushes, so a theme change is a handful of color animations.
            auto tileFill = c.CreateLinearGradientBrush();
            tileFill.StartPoint({ 0, 0 });
            tileFill.EndPoint({ 0, 1 });
            tileFillTop = c.CreateColorGradientStop(0.0f, pal.tileFillTop);
            tileFillBottom = c.CreateColorGradientStop(1.0f, pal.tileFillBottom);
            tileFill.ColorStops().Append(tileFillTop);
            tileFill.ColorStops().Append(tileFillBottom);
            tileStroke = c.CreateColorBrush(pal.tileStroke);
            ghostFill = c.CreateColorBrush(pal.ghostFill);
            ghostStroke = c.CreateColorBrush(pal.ghostStroke);
            highlightFill = c.CreateColorBrush(pal.highlightFill);
            highlightStroke = c.CreateColorBrush(pal.highlightStroke);

            size_t n = L.slots.size();
            for (size_t i = 0; i < n; i++)
            {
                auto const& slot = L.slots[i];
                tiles.push_back(MakeTile(slot, i < icons.size() ? icons[i] : nullptr, tileFill));
                tiltX.Children().InsertAtTop(tiles.back().slot);
                auto t = MakeTrail(RayOf(slot.offset, fc), TrailThickness, TrailBrushFor(BrandColorAt(slot.offset.x)),
                                   L"Peak * Pow(Clamp(-d.Head / Depth, 0, 1), 0.6)", TrailOpacity * slot.opacity);
                t.opacity.SetScalarParameter(L"Depth", WarpDepth);
                tileTrails.push_back(t);
            }

            // The logo on top of the tiles: the features pour out of it.
            auto logoSlot = c.CreateContainerVisual();
            tiltX.Children().InsertAtTop(logoSlot);
            logoRig = c.CreateContainerVisual();
            logoSlot.Children().InsertAtTop(logoRig);
            {
                auto [s, st] = RadialSprite({ 190, 190 }, pal.aura, { 1.0f, 0.4f, 0.0f }, { 0.0f, 0.45f, 1.0f });
                aura = s;
                auraStops = st;
                aura.Offset({ -95, -95, 0 });
                aura.CenterPoint({ 95, 95, 0 });
                logoRig.Children().InsertAtTop(aura);
            }
            logoPulse = c.CreateContainerVisual();
            logoRig.Children().InsertAtTop(logoPulse);
            auto logoVisual = c.CreateSpriteVisual();
            logoVisual.Brush(SurfaceBrush(logo));
            logoVisual.Size({ LogoSize, LogoSize });
            logoVisual.Offset({ -LogoSize / 2.0f, -LogoSize / 2.0f, 0 });
            logoPulse.Children().InsertAtTop(logoVisual);

            // A shine sweeping over the logo: a moving gradient masked by the logo's own alpha.
            shineBrush = c.CreateLinearGradientBrush();
            shineBrush.MappingMode(wc::CompositionMappingMode::Absolute);
            shineBrush.StartPoint({ 0, 0 });
            shineBrush.EndPoint({ LogoSize, LogoSize });
            shineBrush.ColorStops().Append(c.CreateColorGradientStop(0.3f, Argb(0, 255, 255, 255)));
            shineBrush.ColorStops().Append(c.CreateColorGradientStop(0.5f, Argb(0xB0, 255, 255, 255)));
            shineBrush.ColorStops().Append(c.CreateColorGradientStop(0.7f, Argb(0, 255, 255, 255)));
            shineBrush.Offset({ -LogoSize * 1.2f, 0 });
            auto mask = c.CreateMaskBrush();
            mask.Source(shineBrush);
            mask.Mask(SurfaceBrush(logo));
            auto shine = c.CreateSpriteVisual();
            shine.Brush(mask);
            shine.Size({ LogoSize, LogoSize });
            shine.Offset(logoVisual.Offset());
            logoPulse.Children().InsertAtTop(shine);

            ApplyEffectsVisibility();
        }

        int TileCount() const { return (int)tiles.size(); }

        // Puts the scene in a hero of `size`; later calls glide the constellation to the new center.
        void SetViewport(float2 size, float rasterizationScale)
        {
            if (size.x <= 0 || size.y <= 0) return;
            Root.Size(size);
            clip.Right(size.x);
            clip.Bottom(size.y + LightSpill);
            // (On whole physical pixels: icons stay crisp at rest.)
            float scale = std::max(rasterizationScale, 1.0f);
            float apexX = std::round(size.x / 2.0f * scale) / scale;
            Apex = { apexX, L.apexY };
            interaction.InsertScalar(L"HalfWidth", std::max(size.x / 2.0f, 1.0f));
            if (!hasViewport)
            {
                hasViewport = true;
                stage.Offset({ Apex.x, Apex.y, 0 });
                auroraRig.Offset({ apexX, 0, 0 });
                auto glide = c.CreateVector3KeyFrameAnimation();
                glide.Target(L"Offset");
                glide.InsertExpressionKeyFrame(1.0f, L"this.FinalValue", easeOutExpo);
                glide.Duration(Ms(450));
                auto implicitAnimations = c.CreateImplicitAnimationCollection();
                implicitAnimations.Insert(L"Offset", glide);
                stage.ImplicitAnimations(implicitAnimations);
                auroraRig.ImplicitAnimations(implicitAnimations);
                return;
            }
            stage.Offset({ Apex.x, Apex.y, 0 });
            auroraRig.Offset({ apexX, 0, 0 });
        }

        // Everything hidden, so nothing flashes while the icons load.
        void HideAll()
        {
            logoRig.Opacity(0);
            dome.Opacity(0);
            flash.Opacity(0);
            ring.Opacity(0);
            for (auto& g : glows) g.sprite.Opacity(0);
            for (auto& t : tiles) t.body.Opacity(0);
            StopTrails();
        }

        // The full "Warp" intro, all of it scheduled in a single frame.
        void PlayIntro()
        {
            entered = true;
            int generation = ++introGeneration;
            logoRig.StopAnimation(L"Offset");
            logoRig.Offset({ 0, 0, 0 });
            for (auto& t : tiles) { t.body.StopAnimation(L"Scale"); t.body.Scale({ 1, 1, 1 }); }

            // 1. Warp: every feature drops out of hyperspace, trailing light, through rushing stars.
            StartTrails();
            auto flight = c.CreateScopedBatch(wc::CompositionBatchTypes::Animation);
            flightBatch = flight;
            for (size_t i = 0; i < tiles.size(); i++)
            {
                auto& t = tiles[i];
                float launch = i * LaunchStaggerMs;
                t.body.StartAnimation(L"Offset", Vec3(FlightMs, launch, { { 0, { 0, 0, -WarpDepth }, nullptr }, { 1, { 0, 0, 0 }, easeWarp } }));
                t.body.StartAnimation(L"Opacity", Scalar(180, launch, { { 0, 0, nullptr }, { 1, t.layout.opacity, easeOutCubic } }));
                auto depth = tileTrails[i].depth;
                depth.StartAnimation(L"Head", Scalar(FlightMs, launch, { { 0, -WarpDepth, nullptr }, { 1, 0, easeWarp } }));
                depth.StartAnimation(L"Tail", Scalar(FlightMs, launch + TrailLagMs, { { 0, -WarpDepth, nullptr }, { 1, 0, easeWarp } }));
            }
            for (size_t i = 0; i < stars.size(); i++)
            {
                auto const& s = stars[i];
                auto depth = starTrails[i].depth;
                float end = s.startZ + StarTravel;
                depth.StartAnimation(L"Head", Scalar(s.durationMs, s.delayMs, { { 0, s.startZ, nullptr }, { 1, end, easeWarp } }));
                depth.StartAnimation(L"Tail", Scalar(s.durationMs, s.delayMs + TrailLagMs, { { 0, s.startZ, nullptr }, { 1, end, easeWarp } }));
                depth.StartAnimation(L"Life", Scalar(s.durationMs, s.delayMs, { { 0, 0, nullptr }, { 1, 1, nullptr } }));
            }
            flight.End();
            flight.Completed([this, generation, alive = std::weak_ptr<bool>(alive)](auto&&, auto&&)
                {
                    // (The streaks are only needed during the flight.)
                    if (auto a = alive.lock(); a && *a && generation == introGeneration) StopTrails();
                });

            // 2. Slam: the logo drops in last, hits the stage and pops back.
            logoRig.StartAnimation(L"Opacity", Scalar(90, SlamStartMs, { { 0, 0, nullptr }, { 1, 1, nullptr } }));
            logoRig.StartAnimation(L"Scale", Vec3(SlamMs, SlamStartMs, { { 0, Uniform(SlamScale), nullptr }, { 1, { 1, 1, 1 }, easeInQuad } }));
            logoPulse.StartAnimation(L"Scale", Vec3(460, ImpactMs, { { 0, { 1, 1, 1 }, nullptr }, { 0.2f, Uniform(0.92f), easeOutCubic }, { 1, { 1, 1, 1 }, easeOutBack } }));
            const float k = ShakeAmplitude;
            shake.StartAnimation(L"Offset", Vec3(ShakeMs, ImpactMs, { { 0, { 0, 0, 0 }, nullptr }, { 0.1f, { k, -k * 0.7f, 0 }, nullptr },
                                                                        { 0.3f, { -k * 0.75f, k * 0.45f, 0 }, nullptr }, { 0.55f, { k * 0.35f, -k * 0.2f, 0 }, nullptr },
                                                                        { 1, { 0, 0, 0 }, easeInOutSine } }));

            // 3. Impact: a white-hot flash, and the brand colors bursting out as light.
            flash.StartAnimation(L"Opacity", Scalar(FlashMs, ImpactMs, { { 0, 0, nullptr }, { 0.1f, 1, easeOutCubic }, { 1, 0, easeInQuad } }));
            flash.StartAnimation(L"Scale", Vec3(FlashMs, ImpactMs, { { 0, Uniform(0.3f), nullptr }, { 1, Uniform(2.3f), easeOutExpo } }));
            for (size_t i = 0; i < glows.size(); i++)
            {
                auto& g = glows[i];
                float delay = ImpactMs + std::abs((float)i - 1.5f) * 40.0f;
                g.sprite.StartAnimation(L"Opacity", Scalar(GlowMs, delay, { { 0, 0, nullptr }, { 0.22f, 1, easeOutCubic }, { 1, pal.auroraRestOpacity, easeInOutSine } }));
                g.sprite.StartAnimation(L"Scale", Vec3(GlowMs, delay, { { 0, Uniform(0.15f), nullptr }, { 1, { 1, 1, 1 }, easeOutExpo } }));
                g.sprite.StartAnimation(L"Offset", Vec3(GlowMs, delay, { { 0, { g.origin.x, g.origin.y, 0 }, nullptr }, { 1, { g.home.x, g.home.y, 0 }, easeOutExpo } }));
            }

            // 4. Sunrise: the dome of light grows out of the logo.
            float dawn = ImpactMs - 40.0f;
            dome.StartAnimation(L"Opacity", Scalar(200, dawn, { { 0, 0, nullptr }, { 1, 1, nullptr } }));
            domeBrush.StartAnimation(L"EllipseCenter", Vec2(DomeMs, dawn, { { 0, { DomeCenter().x, L.apexY + DomeBleed }, nullptr }, { 1, DomeCenter(), easeOutExpo } }));
            domeBrush.StartAnimation(L"EllipseRadius", Vec2(DomeMs, dawn, { { 0, { 90, 60 }, nullptr }, { 1, DomeRadius(), easeOutExpo } }));

            // 5. Shockwave: a ring in the brand colors ripples out and bumps every tile it passes.
            float ringStart = LogoSize / 2.0f, ringEnd = L.maxSlotDistance + 120.0f;
            auto radius = Delayed(c.CreateVector2KeyFrameAnimation(), RingMs, ImpactMs);
            for (int s = 0; s <= 12; s++)
            {
                float t = s / 12.0f, r = ringStart + (ringEnd - ringStart) * EaseOutCubic(t);
                radius.InsertKeyFrame(t, { r, r }, linear);
            }
            ringGeometry.StartAnimation(L"Radius", radius);
            ringShape.StartAnimation(L"StrokeThickness", Scalar(RingMs, ImpactMs, { { 0, RingThickness, nullptr }, { 1, 1, easeOutCubic } }));
            ring.StartAnimation(L"Opacity", Scalar(RingMs, ImpactMs, { { 0, 0, nullptr }, { 0.04f, RingOpacity, nullptr }, { 0.55f, RingOpacity * 0.53f, nullptr }, { 1, 0, easeInOutSine } }));
            for (auto& t : tiles)
            {
                float reach = std::clamp((t.layout.distance - ringStart) / (ringEnd - ringStart), 0.0f, 1.0f);
                float arrival = ImpactMs + PulseSpreadMs * (1.0f - std::cbrt(1.0f - reach));
                float strength = t.ghost ? 1.0f + (TilePulse - 1.0f) / 2.0f : TilePulse;
                t.floater.StartAnimation(L"Scale", Vec3(TilePulseMs, arrival - 60, { { 0, { 1, 1, 1 }, nullptr }, { 0.32f, Uniform(strength), easeOutCubic }, { 1, { 1, 1, 1 }, easeInOutSine } }));
            }
            StartShine(ImpactMs + 120);
            // 6. Alive.
            StartIdle(IdleStartMs);
        }

        // A short entrance for coming back to the welcome.
        void PlaySettle()
        {
            entered = true;
            introGeneration++;
            StopTrails();
            shake.StopAnimation(L"Offset");
            shake.Offset({ 0, 0, 0 });
            logoRig.StartAnimation(L"Opacity", Scalar(SettleMs * 0.6f, 0, { { 0, 0, nullptr }, { 1, 1, easeOutCubic } }));
            logoRig.StartAnimation(L"Scale", Vec3(SettleMs, 0, { { 0, Uniform(0.85f), nullptr }, { 1, { 1, 1, 1 }, easeOutExpo } }));
            logoRig.StopAnimation(L"Offset");
            logoRig.Offset({ 0, 0, 0 });
            logoPulse.StopAnimation(L"Scale");
            logoPulse.Scale({ 1, 1, 1 });
            dome.StartAnimation(L"Opacity", Scalar(SettleMs, 0, { { 0, 0, nullptr }, { 1, 1, easeOutCubic } }));
            ResetDome();
            flash.StopAnimation(L"Opacity");
            flash.Opacity(0);
            ring.StopAnimation(L"Opacity");
            ring.Opacity(0);
            for (auto& g : glows)
            {
                g.sprite.StartAnimation(L"Opacity", Scalar(SettleMs * 2, 0, { { 0, 0, nullptr }, { 1, pal.auroraRestOpacity, easeOutCubic } }));
                g.sprite.StopAnimation(L"Scale");
                g.sprite.StopAnimation(L"Offset");
                g.sprite.Scale({ 1, 1, 1 });
                g.sprite.Offset({ g.home.x, g.home.y, 0 });
            }
            for (size_t i = 0; i < tiles.size(); i++)
            {
                auto& t = tiles[i];
                float delay = i * SettleStaggerMs;
                t.body.StopAnimation(L"Offset");
                t.body.Offset({ 0, 0, 0 });
                t.floater.StopAnimation(L"Scale");
                t.floater.Scale({ 1, 1, 1 });
                t.body.StartAnimation(L"Opacity", Scalar(SettleMs * 0.7f, delay, { { 0, 0, nullptr }, { 1, t.layout.opacity, easeOutCubic } }));
                t.body.StartAnimation(L"Scale", Vec3(SettleMs, delay, { { 0, Uniform(0.82f), nullptr }, { 1, { 1, 1, 1 }, easeOutExpo } }));
            }
            StartShine(SettleMs + 250);
            StartIdle(SettleMs);
        }

        // The final picture without any motion (Windows' animation effects off).
        void ShowFinalState()
        {
            entered = true;
            introGeneration++;
            StopTrails();
            for (auto p : { L"Offset" }) shake.StopAnimation(p);
            shake.Offset({ 0, 0, 0 });
            for (auto p : { L"Opacity", L"Scale", L"Offset" }) logoRig.StopAnimation(p);
            logoRig.Opacity(1);
            logoRig.Scale({ 1, 1, 1 });
            logoRig.Offset({ 0, 0, 0 });
            logoPulse.StopAnimation(L"Scale");
            logoPulse.Scale({ 1, 1, 1 });
            aura.StopAnimation(L"Opacity");
            aura.StopAnimation(L"Scale");
            aura.Opacity(0.7f);
            aura.Scale({ 1, 1, 1 });
            dome.StopAnimation(L"Opacity");
            dome.Opacity(1);
            ResetDome();
            flash.StopAnimation(L"Opacity");
            flash.StopAnimation(L"Scale");
            flash.Opacity(0);
            ring.StopAnimation(L"Opacity");
            ring.Opacity(0);
            for (auto& g : glows)
            {
                for (auto p : { L"Opacity", L"Scale", L"Offset" }) g.sprite.StopAnimation(p);
                g.drift.StopAnimation(L"Offset");
                g.drift.StopAnimation(L"Opacity");
                g.sprite.Opacity(pal.auroraRestOpacity);
                g.sprite.Scale({ 1, 1, 1 });
                g.sprite.Offset({ g.home.x, g.home.y, 0 });
            }
            for (auto& t : tiles)
            {
                for (auto p : { L"Opacity", L"Scale", L"Offset" }) t.body.StopAnimation(p);
                t.body.Opacity(t.layout.opacity);
                t.body.Scale({ 1, 1, 1 });
                t.body.Offset({ 0, 0, 0 });
                t.floater.StopAnimation(L"Scale");
                t.floater.StopAnimation(L"Offset");
                t.floater.Scale({ 1, 1, 1 });
                t.floater.Offset({ 0, 0, 0 });
            }
            shineBrush.StopAnimation(L"Offset");
            shineBrush.Offset({ -LogoSize * 1.2f, 0 });
        }

        // The pointer wired to the scene: a dock-like magnification and a slight 3D tilt, all of it
        // on the compositor thread. (Mirrored on the CPU by Layout for hit testing.)
        void EnablePointerEffects(wc::CompositionPropertySet const& pointer)
        {
            if (!magnify)
            {
                std::wstring nearExpr = L"Square(1 - Square(Min(Length(pointer.Position.XY - stage.Offset.XY - this.Target.Offset.XY) / h.Radius, 1)))";
                magnify = PointerExpression(pointer, L"Vector3(1, 1, 1) + Vector3(1, 1, 0) * (h.Boost * h.Strength * " + nearExpr + L")");
                tiltYExpr = PointerExpression(pointer, L"h.Strength * h.MaxTilt * Clamp((pointer.Position.X - stage.Offset.X) / h.HalfWidth, -1, 1)");
                tiltXExpr = PointerExpression(pointer, L"-h.Strength * h.MaxTilt * Clamp((pointer.Position.Y - stage.Offset.Y + h.CenterY) / h.HalfHeight, -1, 1)");
                parallax = PointerExpression(pointer, L"Vector3(-h.Strength * 18 * Clamp((pointer.Position.X - stage.Offset.X) / h.HalfWidth, -1, 1), "
                                                      L"-h.Strength * 8 * Clamp((pointer.Position.Y - stage.Offset.Y + h.CenterY) / h.HalfHeight, -1, 1), 0)");
            }
            for (auto& t : tiles)
                if (!t.ghost) t.slot.StartAnimation(L"Scale", magnify);
            tiltY.StartAnimation(L"RotationAngleInDegrees", tiltYExpr);
            tiltX.StartAnimation(L"RotationAngleInDegrees", tiltXExpr);
            auroraParallax.StartAnimation(L"Offset", parallax);
        }

        void DisablePointerEffects()
        {
            interaction.StopAnimation(L"Strength");
            interaction.InsertScalar(L"Strength", 0.0f);
            for (auto& t : tiles) { t.slot.StopAnimation(L"Scale"); t.slot.Scale({ 1, 1, 1 }); }
            tiltY.StopAnimation(L"RotationAngleInDegrees");
            tiltY.RotationAngleInDegrees(0);
            tiltX.StopAnimation(L"RotationAngleInDegrees");
            tiltX.RotationAngleInDegrees(0);
            auroraParallax.StopAnimation(L"Offset");
            auroraParallax.Offset({ 0, 0, 0 });
        }

        void ResumeIdle()
        {
            StartShine(SettleMs);
            StartIdle(0);
        }

        // The pointer effects eased in (pointer over the hero) or out.
        void SetPointerActive(bool active)
        {
            interaction.StartAnimation(L"Strength", Scalar(active ? 400.0f : 700.0f, 0, { { 1, active ? 1.0f : 0.0f, easeOutCubic } }));
        }

        // The hover look on tile `index` (-1: none).
        void SetHighlightedTile(int index)
        {
            if (index == highlighted) return;
            if (highlighted >= 0 && tiles[highlighted].highlight)
                tiles[highlighted].highlight.StartAnimation(L"Opacity", Scalar(260, 0, { { 1, 0, easeOutCubic } }));
            highlighted = index;
            if (index >= 0 && tiles[index].highlight)
                tiles[index].highlight.StartAnimation(L"Opacity", Scalar(140, 0, { { 1, 1, easeOutCubic } }));
        }

        void ApplyPalette(Palette const& p, bool animate)
        {
            pal = p;
            ApplyEffectsVisibility();
            for (size_t i = 0; i < domeStops.size(); i++) SetColor(domeStops[i], WithAlpha(p.dome, DomeStopAlphas[i]), animate);
            SetColor(tileFillTop, p.tileFillTop, animate);
            SetColor(tileFillBottom, p.tileFillBottom, animate);
            SetColor(tileStroke, p.tileStroke, animate);
            SetColor(ghostFill, p.ghostFill, animate);
            SetColor(ghostStroke, p.ghostStroke, animate);
            const float flashAlphas[] = { 1.0f, 0.55f, 0.18f, 0.0f };
            for (size_t i = 0; i < flashStops.size(); i++) SetColor(flashStops[i], WithAlpha(p.flash, flashAlphas[i]), animate);
            SetColor(starlightStops[0], WithAlpha(p.starlight, 0), animate);
            SetColor(starlightStops[1], p.starlight, animate);
            SetColor(highlightFill, p.highlightFill, animate);
            SetColor(highlightStroke, p.highlightStroke, animate);
            for (auto& t : tiles)
                if (t.highlightShape) t.highlightShape.StrokeThickness(p.highlightStrokeThickness);
            const float auraAlphas[] = { 1.0f, 0.4f, 0.0f };
            for (size_t i = 0; i < auraStops.size(); i++) SetColor(auraStops[i], WithAlpha(p.aura, auraAlphas[i]), animate);
            for (size_t gi = 0; gi < glows.size(); gi++)
            {
                auto a = GlowAlphas(p.glowAlpha);
                for (size_t i = 0; i < glows[gi].stops.size(); i++) SetColor(glows[gi].stops[i], WithAlpha(BrandColors[gi], a[i]), animate);
                if (!entered) continue;
                if (animate) glows[gi].sprite.StartAnimation(L"Opacity", Scalar(300, 0, { { 1, p.auroraRestOpacity, easeOutCubic } }));
                else { glows[gi].sprite.StopAnimation(L"Opacity"); glows[gi].sprite.Opacity(p.auroraRestOpacity); }
            }
        }

        void Close()
        {
            *alive = false;
            if (Root) Root.Children().RemoveAll();
        }

    private:
        using Ease = wc::CompositionEasingFunction;
        // A key frame: where (0..1), the value, its easing (none: linear).
        struct KS { float p, v; Ease e{ nullptr }; };
        struct KV3 { float p; float3 v; Ease e{ nullptr }; };
        struct KV2 { float p; float2 v; Ease e{ nullptr }; };
        struct Tile { Slot layout; bool ghost; wc::ContainerVisual slot{ nullptr }, floater{ nullptr }, body{ nullptr }; wc::ShapeVisual highlight{ nullptr }; wc::CompositionSpriteShape highlightShape{ nullptr }; };
        struct Glow { wc::ContainerVisual drift{ nullptr }; wc::SpriteVisual sprite{ nullptr }; std::vector<wc::CompositionColorGradientStop> stops; float2 home, origin; };
        struct Trail { wc::SpriteVisual sprite{ nullptr }; wc::CompositionPropertySet depth{ nullptr }; wc::ExpressionAnimation offset{ nullptr }, size{ nullptr }, opacity{ nullptr }; };

        static constexpr float ShakeMs = 320, FlashMs = 620, DomeMs = 1100, GlowMs = 1500, RingMs = 1000, PulseSpreadMs = 900, TilePulseMs = 560;
        static constexpr float ShineIntervalMs = 7000, IdleStartMs = 2100, SettleMs = 450, SettleStaggerMs = 7;
        static constexpr float WarpDepth = 3600, SlamScale = 2.6f, ShakeAmplitude = 3, TilePulse = 1.1f, RingOpacity = 0.4f, RingThickness = 8;
        static constexpr float TrailLagMs = 55, TrailOpacity = 0.75f, TrailThickness = 18;
        static constexpr int StarCount = 70;
        static constexpr float StarOpacity = 0.8f, StarTravel = 6200, StarFadeInMs = 90, StarCullDepth = 620;
        static constexpr float CornerRadius = 8, LightSpill = 480, DomeWidth = 2000, DomeBleed = 24;
        static constexpr float DomeStopAlphas[6] = { 1.0f, 1.0f, 0.82f, 0.45f, 0.14f, 0.0f };
        static float2 DomeCenter() { return { DomeWidth / 2.0f, DomeBleed - 90.0f }; }
        static float2 DomeRadius() { return { 1000.0f, 420.0f }; }
        static float3 Uniform(float v) { return { v, v, 1.0f }; }
        static float EaseOutCubic(float t) { return 1.0f - (1.0f - t) * (1.0f - t) * (1.0f - t); }
        static std::vector<float> GlowAlphas(float peak) { return { peak, peak * 0.55f, peak * 0.2f, 0.0f }; }
        static winrt::Windows::Foundation::TimeSpan Ms(float ms) { return winrt::Windows::Foundation::TimeSpan{ (int64_t)(ms * 10000.0f) }; }

        wc::Compositor c{ nullptr };
        Layout L;
        Palette pal;
        std::shared_ptr<bool> alive = std::make_shared<bool>(true);
        Ease linear{ nullptr }, easeOutExpo{ nullptr }, easeOutCubic{ nullptr }, easeInOutSine{ nullptr }, easeInQuad{ nullptr }, easeWarp{ nullptr }, easeOutBack{ nullptr };
        wc::RectangleClip clip{ nullptr };
        wc::ContainerVisual shake{ nullptr }, auroraRig{ nullptr }, auroraParallax{ nullptr }, stage{ nullptr }, trails{ nullptr }, tiltY{ nullptr }, tiltX{ nullptr }, logoRig{ nullptr }, logoPulse{ nullptr };
        wc::SpriteVisual dome{ nullptr }, flash{ nullptr }, aura{ nullptr };
        wc::CompositionRadialGradientBrush domeBrush{ nullptr };
        std::vector<wc::CompositionColorGradientStop> domeStops, flashStops, auraStops, starlightStops;
        std::vector<Glow> glows;
        std::map<uint32_t, wc::CompositionBrush> trailBrushes;
        wc::CompositionBrush trailMask{ nullptr }, starlightBrush{ nullptr };
        std::vector<Star> stars;
        std::vector<Trail> starTrails, tileTrails;
        wc::ShapeVisual ring{ nullptr };
        wc::CompositionEllipseGeometry ringGeometry{ nullptr };
        wc::CompositionSpriteShape ringShape{ nullptr };
        std::vector<Tile> tiles;
        wc::CompositionColorGradientStop tileFillTop{ nullptr }, tileFillBottom{ nullptr };
        wc::CompositionColorBrush tileStroke{ nullptr }, ghostFill{ nullptr }, ghostStroke{ nullptr }, highlightFill{ nullptr }, highlightStroke{ nullptr };
        wc::CompositionLinearGradientBrush shineBrush{ nullptr };
        wc::CompositionPropertySet interaction{ nullptr };
        wc::ExpressionAnimation magnify{ nullptr }, tiltYExpr{ nullptr }, tiltXExpr{ nullptr }, parallax{ nullptr };
        wc::CompositionScopedBatch flightBatch{ nullptr };
        int highlighted = -1, introGeneration = 0;
        bool trailsActive = false, hasViewport = false, entered = false;

        template <class A> A Delayed(A a, float durationMs, float delayMs)
        {
            a.Duration(Ms(std::max(durationMs, 1.0f)));
            a.DelayTime(Ms(std::max(delayMs, 0.0f)));
            a.DelayBehavior(wc::AnimationDelayBehavior::SetInitialValueBeforeDelay);
            return a;
        }

        wc::ScalarKeyFrameAnimation Scalar(float dur, float delay, std::initializer_list<KS> frames)
        {
            auto a = Delayed(c.CreateScalarKeyFrameAnimation(), dur, delay);
            for (auto const& f : frames) a.InsertKeyFrame(f.p, f.v, f.e ? f.e : linear);
            return a;
        }

        wc::Vector3KeyFrameAnimation Vec3(float dur, float delay, std::initializer_list<KV3> frames)
        {
            auto a = Delayed(c.CreateVector3KeyFrameAnimation(), dur, delay);
            for (auto const& f : frames) a.InsertKeyFrame(f.p, f.v, f.e ? f.e : linear);
            return a;
        }

        wc::Vector2KeyFrameAnimation Vec2(float dur, float delay, std::initializer_list<KV2> frames)
        {
            auto a = Delayed(c.CreateVector2KeyFrameAnimation(), dur, delay);
            for (auto const& f : frames) a.InsertKeyFrame(f.p, f.v, f.e ? f.e : linear);
            return a;
        }

        void StartIdle(float startMs)
        {
            for (size_t i = 0; i < tiles.size(); i++)
            {
                float period = 2300.0f + Hash((int)i + 101) * 1300.0f;
                auto bob = Delayed(c.CreateVector3KeyFrameAnimation(), period, startMs + Hash((int)i + 57) * 1600.0f);
                bob.InsertKeyFrame(0, { 0, 0, 0 }, linear);
                bob.InsertKeyFrame(1, { 0, -BobAmplitude, 0 }, easeInOutSine);
                bob.IterationBehavior(wc::AnimationIterationBehavior::Forever);
                bob.Direction(wc::AnimationDirection::Alternate);
                tiles[i].floater.StartAnimation(L"Offset", bob);
            }
            for (size_t i = 0; i < glows.size(); i++)
            {
                float period = 11000.0f + Hash((int)i + 7) * 7000.0f;
                auto drift = Delayed(c.CreateVector3KeyFrameAnimation(), period, startMs);
                drift.InsertKeyFrame(0, { 0, 0, 0 }, linear);
                drift.InsertKeyFrame(1, { (Hash((int)i + 3) - 0.5f) * 120.0f, (Hash((int)i + 5) - 0.5f) * 50.0f, 0 }, easeInOutSine);
                drift.IterationBehavior(wc::AnimationIterationBehavior::Forever);
                drift.Direction(wc::AnimationDirection::Alternate);
                glows[i].drift.StartAnimation(L"Offset", drift);
                auto breathe = Scalar(period * 0.7f, startMs, { { 0, 1, nullptr }, { 1, 0.55f, easeInOutSine } });
                breathe.IterationBehavior(wc::AnimationIterationBehavior::Forever);
                breathe.Direction(wc::AnimationDirection::Alternate);
                glows[i].drift.StartAnimation(L"Opacity", breathe);
            }
            float auraDelay = std::max(startMs - 1500.0f, 0.0f);
            auto auraOpacity = Scalar(3400, auraDelay, { { 0, 0.55f, nullptr }, { 1, 1, easeInOutSine } });
            auraOpacity.IterationBehavior(wc::AnimationIterationBehavior::Forever);
            auraOpacity.Direction(wc::AnimationDirection::Alternate);
            aura.StartAnimation(L"Opacity", auraOpacity);
            auto auraScale = Vec3(3400, auraDelay, { { 0, Uniform(0.92f), nullptr }, { 1, Uniform(1.1f), easeInOutSine } });
            auraScale.IterationBehavior(wc::AnimationIterationBehavior::Forever);
            auraScale.Direction(wc::AnimationDirection::Alternate);
            aura.StartAnimation(L"Scale", auraScale);
        }

        void ResetDome()
        {
            domeBrush.StopAnimation(L"EllipseCenter");
            domeBrush.StopAnimation(L"EllipseRadius");
            domeBrush.EllipseCenter(DomeCenter());
            domeBrush.EllipseRadius(DomeRadius());
        }

        void StartShine(float delayMs)
        {
            float travel = LogoSize * 1.2f;
            auto shine = Delayed(c.CreateVector2KeyFrameAnimation(), ShineIntervalMs, delayMs);
            shine.InsertKeyFrame(0, { -travel, 0 }, linear);
            shine.InsertKeyFrame(0.12f, { travel, 0 }, easeInOutSine);
            shine.InsertKeyFrame(1, { travel, 0 }, linear);
            shine.IterationBehavior(wc::AnimationIterationBehavior::Forever);
            shineBrush.StartAnimation(L"Offset", shine);
        }

        void ApplyEffectsVisibility()
        {
            auroraRig.IsVisible(pal.showEffects);
            ring.IsVisible(pal.showEffects);
            aura.IsVisible(pal.showEffects);
            trails.IsVisible(pal.showEffects && trailsActive);
        }

        void StartTrails()
        {
            trailsActive = true;
            for (auto& t : starTrails) StartTrail(t);
            for (auto& t : tileTrails) StartTrail(t);
            ApplyEffectsVisibility();
        }

        static void StartTrail(Trail& t)
        {
            t.sprite.StartAnimation(L"Offset", t.offset);
            t.sprite.StartAnimation(L"Size", t.size);
            t.sprite.StartAnimation(L"Opacity", t.opacity);
        }

        static void StopTrail(Trail& t)
        {
            for (auto p : { L"Offset", L"Size", L"Opacity" }) t.sprite.StopAnimation(p);
            for (auto p : { L"Head", L"Tail", L"Life" }) t.depth.StopAnimation(p);
            t.sprite.Opacity(0);
        }

        void StopTrails()
        {
            trailsActive = false;
            trails.IsVisible(false);
            for (auto& t : starTrails) StopTrail(t);
            for (auto& t : tileTrails) StopTrail(t);
        }

        // A light streak on `ray`, from the projection of depth "Tail" to that of depth "Head" (its
        // Depth property set); its thickness follows the head's perspective, as a line drawn in 3D.
        Trail MakeTrail(Ray ray, float thickness, wc::CompositionBrush const& brush, std::wstring const& opacityExpression, float peak)
        {
            auto rayVisual = c.CreateContainerVisual();
            rayVisual.RotationAngle(ray.angle);
            trails.Children().InsertAtTop(rayVisual);
            auto sprite = c.CreateSpriteVisual();
            sprite.Brush(brush);
            sprite.Opacity(0);
            rayVisual.Children().InsertAtTop(sprite);
            auto depth = c.CreatePropertySet();
            depth.InsertScalar(L"Head", 0.0f);
            depth.InsertScalar(L"Tail", 0.0f);
            depth.InsertScalar(L"Life", 1.0f);
            std::wstring head = L"Max(1 - d.Head / Focal, MinW)", tail = L"Max(1 - d.Tail / Focal, MinW)";
            auto offset = TrailExpression(L"Vector3(Reach / " + tail + L", -Width / (2 * " + head + L"), 0)", depth, ray, thickness);
            auto size = TrailExpression(L"Vector2(Reach / " + head + L" - Reach / " + tail + L", Width / " + head + L")", depth, ray, thickness);
            auto opacity = TrailExpression(opacityExpression, depth, ray, thickness);
            opacity.SetScalarParameter(L"Peak", peak);
            return { sprite, depth, offset, size, opacity };
        }

        wc::ExpressionAnimation TrailExpression(std::wstring const& e, wc::CompositionPropertySet const& depth, Ray ray, float thickness)
        {
            auto a = c.CreateExpressionAnimation(e);
            a.SetReferenceParameter(L"d", depth);
            a.SetScalarParameter(L"Reach", ray.length);
            a.SetScalarParameter(L"Width", thickness);
            a.SetScalarParameter(L"Focal", PerspectiveDistance);
            a.SetScalarParameter(L"MinW", MinPerspectiveDivisor);
            return a;
        }

        wc::CompositionBrush TrailBrushFor(Color col)
        {
            uint32_t key = (col.A << 24) | (col.R << 16) | (col.G << 8) | col.B;
            if (auto it = trailBrushes.find(key); it != trailBrushes.end()) return it->second;
            auto b = TrailBrush(col).first;
            trailBrushes.emplace(key, b);
            return b;
        }

        // A streak fades in from its tail (the sprite's left) to its head.
        std::pair<wc::CompositionBrush, std::vector<wc::CompositionColorGradientStop>> TrailBrush(Color col)
        {
            auto gradient = c.CreateLinearGradientBrush();
            gradient.StartPoint({ 0, 0 });
            gradient.EndPoint({ 1, 0 });
            std::vector<wc::CompositionColorGradientStop> stops{ c.CreateColorGradientStop(0.0f, WithAlpha(col, 0)), c.CreateColorGradientStop(1.0f, col) };
            for (auto& s : stops) gradient.ColorStops().Append(s);
            auto streak = c.CreateMaskBrush();
            streak.Source(gradient);
            streak.Mask(trailMask);
            return { streak, stops };
        }

        // A soft ellipse that feathers a streak's sides and rounds its ends (a comet of light, not a
        // hard rectangle); its focus leans to the head, which stays bright and round.
        wc::CompositionBrush MakeTrailMask()
        {
            auto m = c.CreateRadialGradientBrush();
            m.EllipseCenter({ 0.5f, 0.5f });
            m.EllipseRadius({ 0.5f, 0.5f });
            m.GradientOriginOffset({ 0.3f, 0.0f });
            m.ColorStops().Append(c.CreateColorGradientStop(0.0f, Argb(0xFF, 0xFF, 0xFF, 0xFF)));
            m.ColorStops().Append(c.CreateColorGradientStop(0.4f, Argb(0xE6, 0xFF, 0xFF, 0xFF)));
            m.ColorStops().Append(c.CreateColorGradientStop(1.0f, Argb(0x00, 0xFF, 0xFF, 0xFF)));
            return m;
        }

        Tile MakeTile(Slot const& s, wc::ICompositionSurface const& icon, wc::CompositionBrush const& tileFill)
        {
            const float size = TileSize;
            bool ghost = !icon;
            auto slotVisual = c.CreateContainerVisual();
            slotVisual.Offset({ s.offset.x, s.offset.y, 0 });
            auto floater = c.CreateContainerVisual();
            slotVisual.Children().InsertAtTop(floater);
            auto body = c.CreateContainerVisual();
            floater.Children().InsertAtTop(body);

            auto geometry = c.CreateRoundedRectangleGeometry();
            geometry.Offset({ 0.5f, 0.5f });
            geometry.Size({ size - 1.0f, size - 1.0f });
            geometry.CornerRadius({ TileCornerRadius, TileCornerRadius });
            auto glassShape = c.CreateSpriteShape(geometry);
            glassShape.FillBrush(ghost ? wc::CompositionBrush(ghostFill) : tileFill);
            glassShape.StrokeBrush(ghost ? ghostStroke : tileStroke);
            glassShape.StrokeThickness(1.0f);
            auto glass = c.CreateShapeVisual();
            glass.Size({ size, size });
            glass.Offset({ -size / 2.0f, -size / 2.0f, 0 });
            glass.Shapes().Append(glassShape);
            body.Children().InsertAtTop(glass);
            if (ghost) return { s, true, slotVisual, floater, body };

            // Fluent-style hover: a lighter fill and a neutral edge, under the icon.
            auto hs = c.CreateSpriteShape(geometry);
            hs.FillBrush(highlightFill);
            hs.StrokeBrush(highlightStroke);
            hs.StrokeThickness(pal.highlightStrokeThickness);
            auto highlight = c.CreateShapeVisual();
            highlight.Size(glass.Size());
            highlight.Offset(glass.Offset());
            highlight.Opacity(0);
            highlight.Shapes().Append(hs);
            body.Children().InsertAtTop(highlight);

            auto iconVisual = c.CreateSpriteVisual();
            iconVisual.Brush(SurfaceBrush(icon));
            iconVisual.Size({ IconSize, IconSize });
            iconVisual.Offset({ -IconSize / 2.0f, -IconSize / 2.0f, 0 });
            body.Children().InsertAtTop(iconVisual);
            return { s, false, slotVisual, floater, body, highlight, hs };
        }

        Glow MakeGlow(Color col, float alpha, float2 home)
        {
            const float2 size{ 620, 400 };
            auto drift = c.CreateContainerVisual();
            auto [sprite, stops] = RadialSprite(size, col, GlowAlphas(alpha), { 0.0f, 0.35f, 0.7f, 1.0f });
            sprite.CenterPoint({ size.x / 2.0f, size.y / 2.0f, 0 });
            // (Home and origin are top-left positions: the glow centered on its point.)
            float2 centeredHome = float2{ home.x, L.apexY + home.y } - size / 2.0f;
            float2 origin = float2{ 0, L.apexY } - size / 2.0f;
            sprite.Offset({ centeredHome.x, centeredHome.y, 0 });
            drift.Children().InsertAtTop(sprite);
            return { drift, sprite, stops, centeredHome, origin };
        }

        std::pair<wc::SpriteVisual, std::vector<wc::CompositionColorGradientStop>> RadialSprite(float2 size, Color col, std::vector<float> const& alphas, std::vector<float> const& offsets)
        {
            auto brush = c.CreateRadialGradientBrush();
            std::vector<wc::CompositionColorGradientStop> stops;
            for (size_t i = 0; i < alphas.size(); i++)
            {
                stops.push_back(c.CreateColorGradientStop(offsets[i], WithAlpha(col, alphas[i])));
                brush.ColorStops().Append(stops.back());
            }
            auto sprite = c.CreateSpriteVisual();
            sprite.Brush(brush);
            sprite.Size(size);
            return { sprite, stops };
        }

        wc::CompositionSurfaceBrush SurfaceBrush(wc::ICompositionSurface const& s)
        {
            auto b = c.CreateSurfaceBrush(s);
            b.Stretch(wc::CompositionStretch::Uniform);
            b.BitmapInterpolationMode(wc::CompositionBitmapInterpolationMode::Linear);
            return b;
        }

        template <class T> void SetColor(T const& target, Color col, bool animate)
        {
            if (animate)
            {
                auto a = Delayed(c.CreateColorKeyFrameAnimation(), 300, 0);
                a.InsertKeyFrame(1.0f, col, easeOutCubic);
                target.StartAnimation(L"Color", a);
                return;
            }
            target.StopAnimation(L"Color");
            target.Color(col);
        }

        wc::ExpressionAnimation PointerExpression(wc::CompositionPropertySet const& pointer, std::wstring const& e)
        {
            auto a = c.CreateExpressionAnimation(e);
            a.SetReferenceParameter(L"pointer", pointer);
            a.SetReferenceParameter(L"stage", stage);
            a.SetReferenceParameter(L"h", interaction);
            return a;
        }
    };
}
