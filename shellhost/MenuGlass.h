// The glass a menu is made of in the design "Glass": what is behind it, live, blurred by the compositor and given
// the tone of the desktop's glass (crates/render/src/liquid.rs works out the numbers; the core sends them).
#pragma once
#include "Log.h"
#pragma comment(lib, "dxguid.lib")
#include <d2d1effects.h>
#include <d2d1effects_2.h>
#include <windows.graphics.effects.interop.h>
#include <winrt/Windows.Graphics.Effects.h>
#include <winrt/Windows.System.h>
#include <winrt/Windows.UI.Composition.h>
#include <winrt/Microsoft.UI.Composition.SystemBackdrops.h>

namespace dbx
{
    struct MenuGlassNumbers
    {
        bool any = false;
        double radius = 0, width = 0, height = 0;   // visible menu, in DIPs
        double blur = 7.4;          // DIPs
        float rows[12] = {};        // a color matrix: three rows of red, green, blue and what is added
    };

    namespace glass
    {
        namespace wge = winrt::Windows::Graphics::Effects;
        namespace wuc = winrt::Windows::UI::Composition;
        using winrt::Windows::Foundation::PropertyValue;

        // One of Direct2D's effects, as the compositor takes one.
        struct Effect : winrt::implements<Effect, wge::IGraphicsEffect, wge::IGraphicsEffectSource, ABI::Windows::Graphics::Effects::IGraphicsEffectD2D1Interop>
        {
            winrt::hstring name;
            GUID id;
            std::vector<winrt::Windows::Foundation::IInspectable> props;
            std::vector<wge::IGraphicsEffectSource> from;

            Effect(winrt::hstring n, GUID const& i, std::vector<winrt::Windows::Foundation::IInspectable> p, std::vector<wge::IGraphicsEffectSource> f)
                : name(std::move(n)), id(i), props(std::move(p)), from(std::move(f)) {}

            winrt::hstring Name() const { return name; }
            void Name(winrt::hstring const& n) { name = n; }

            HRESULT STDMETHODCALLTYPE GetEffectId(GUID* out) noexcept override { *out = id; return S_OK; }
            HRESULT STDMETHODCALLTYPE GetNamedPropertyMapping(LPCWSTR, UINT*, ABI::Windows::Graphics::Effects::GRAPHICS_EFFECT_PROPERTY_MAPPING*) noexcept override { return E_INVALIDARG; }
            HRESULT STDMETHODCALLTYPE GetPropertyCount(UINT* out) noexcept override { *out = (UINT)props.size(); return S_OK; }
            HRESULT STDMETHODCALLTYPE GetProperty(UINT i, ABI::Windows::Foundation::IPropertyValue** out) noexcept override
            {
                if (i >= props.size()) return E_BOUNDS;
                return winrt::get_unknown(props[i])->QueryInterface(__uuidof(ABI::Windows::Foundation::IPropertyValue), (void**)out);
            }
            HRESULT STDMETHODCALLTYPE GetSource(UINT i, ABI::Windows::Graphics::Effects::IGraphicsEffectSource** out) noexcept override
            {
                if (i >= from.size()) return E_BOUNDS;
                return winrt::get_unknown(from[i])->QueryInterface(__uuidof(ABI::Windows::Graphics::Effects::IGraphicsEffectSource), (void**)out);
            }
            HRESULT STDMETHODCALLTYPE GetSourceCount(UINT* out) noexcept override { *out = (UINT)from.size(); return S_OK; }
        };

        struct Graph
        {
            int n = 0;
            wge::IGraphicsEffectSource Make(GUID const& id, std::vector<winrt::Windows::Foundation::IInspectable> p, std::vector<wge::IGraphicsEffectSource> f)
            {
                return winrt::make<Effect>(L"e" + winrt::to_hstring(++n), id, std::move(p), std::move(f)).as<wge::IGraphicsEffectSource>();
            }
            static winrt::Windows::Foundation::IInspectable F(float v) { return PropertyValue::CreateSingle(v); }
            static winrt::Windows::Foundation::IInspectable U(uint32_t v) { return PropertyValue::CreateUInt32(v); }
            static winrt::Windows::Foundation::IInspectable B(bool v) { return PropertyValue::CreateBoolean(v); }
            static winrt::Windows::Foundation::IInspectable A(std::vector<float> const& v) { return PropertyValue::CreateSingleArray(v); }

            wge::IGraphicsEffectSource Blur(wge::IGraphicsEffectSource const& of, float sigma)
            {
                return Make(CLSID_D2D1GaussianBlur, { F(sigma), U(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED), U(D2D1_BORDER_MODE_HARD) }, { of });
            }
            // (Direct2D has a row for each channel that goes in, a column for each that comes out.)
            wge::IGraphicsEffectSource Matrix(const float* r, wge::IGraphicsEffectSource const& of)
            {
                std::vector<float> m(20);
                for (int out = 0; out < 3; out++)
                {
                    for (int in = 0; in < 3; in++) m[in * 4 + out] = r[out * 4 + in];
                    m[16 + out] = r[out * 4 + 3];
                }
                m[15] = 1;
                return Make(CLSID_D2D1ColorMatrix, { A(m), U(D2D1_COLORMATRIX_ALPHA_MODE_PREMULTIPLIED), B(false) }, { of });
            }
        };

        inline wuc::CompositionEffectBrush Brush(wuc::Compositor const& c, MenuGlassNumbers const& g, double scale)
        {
            Graph make;
            auto fx = make.Matrix(g.rows, make.Blur(wuc::CompositionEffectSourceParameter(L"behind"), (float)(g.blur * scale)));
            auto brush = [&](wge::IGraphicsEffectSource const& effect)
            {
                auto b = c.CreateEffectFactory(effect.as<wge::IGraphicsEffect>()).CreateBrush();
                b.SetSourceParameter(L"behind", c.CreateHostBackdropBrush());
                return b;
            };
            if (g.radius <= 0) return brush(fx);
            try
            {
                // A fixed mask per popup, including a fraction of a physical
                // pixel of softness where the curve crosses a pixel.
                const float r = (float)(g.radius * scale) + 0.75f;
                const float w = std::round((float)(g.width * scale)), h = std::round((float)(g.height * scale));
                auto rect = c.CreateRoundedRectangleGeometry();
                rect.Size({ w, h });
                rect.CornerRadius({ r, r });
                auto shape = c.CreateSpriteShape(rect);
                shape.FillBrush(c.CreateColorBrush({ 255, 255, 255, 255 }));
                auto mask = c.CreateShapeVisual();
                mask.Size({ w, h });
                mask.Shapes().Append(shape);
                auto surface = c.CreateVisualSurface();
                surface.SourceVisual(mask);
                surface.SourceSize({ w, h });
                auto edge = make.Blur(wuc::CompositionEffectSourceParameter(L"mask"), 0.55f);
                auto masked = brush(make.Make(CLSID_D2D1AlphaMask, {}, { fx, edge }));
                masked.SetSourceParameter(L"mask", c.CreateSurfaceBrush(surface));
                return masked;
            }
            catch (winrt::hresult_error const& e) { Log(L"menu glass mask: 0x%08X %s", (unsigned)e.code().value, e.message().c_str()); }
            return brush(fx);
        }
    }

    // As a popup's backdrop.
    struct MenuGlass : winrt::Microsoft::UI::Xaml::Media::SystemBackdropT<MenuGlass>
    {
        using Target = winrt::Microsoft::UI::Composition::ICompositionSupportsSystemBackdrop;
        MenuGlassNumbers numbers;
        explicit MenuGlass(MenuGlassNumbers const& n) : numbers(n) {}

        static winrt::Windows::UI::Composition::Compositor const& Comp()
        {
            static winrt::Windows::UI::Composition::Compositor c = []
            {
                winrt::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread().EnsureSystemDispatcherQueue();
                return winrt::Windows::UI::Composition::Compositor();
            }();
            return c;
        }

        void OnTargetConnected(Target const& target, winrt::Microsoft::UI::Xaml::XamlRoot const& root)
        {
            try { target.SystemBackdrop(glass::Brush(Comp(), numbers, root ? root.RasterizationScale() : 1.0)); }
            catch (winrt::hresult_error const& e) { Log(L"menu glass: 0x%08X %s", (unsigned)e.code().value, e.message().c_str()); }
        }

        void OnTargetDisconnected(Target const& target)
        {
            try { target.SystemBackdrop(nullptr); } catch (winrt::hresult_error const&) {}
        }
    };
}
