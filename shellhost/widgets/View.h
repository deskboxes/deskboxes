#pragma once
#include <functional>
#include <memory>
#include <string>
#include <winrt/Microsoft.UI.Xaml.h>
#include <winrt/Microsoft.UI.Xaml.Media.h>
#include <winrt/Windows.Data.Json.h>
#include <winrt/Windows.UI.h>

// The widgets' contents, drawn with WinUI (`deskboxes-shellhost.exe --widgets`). The core draws each
// widget's card (glass, outline, shadow) and what moves; this process has what is on the card while
// the widget is at rest. See docs/ARCHITECTURE.md §18.
namespace dbx::widgets
{
    // A widget's colors and font, as the core works them out for the card it draws.
    struct Look
    {
        bool light = false;
        winrt::Windows::UI::Color fg{ 255, 255, 255, 255 }, fg2{ 189, 255, 255, 255 }, fg3{ 128, 255, 255, 255 },
            line{ 36, 255, 255, 255 }, accent{ 255, 96, 205, 255 }, onAccent{ 255, 0, 0, 0 };
        std::wstring font;
    };

    // What a widget is, as the core has it saved.
    struct Model
    {
        long long id = 0;
        std::wstring kind, size;   // size: "s", "m" or "l"
        double w = 0, h = 0;       // DIPs
        winrt::Windows::Data::Json::JsonObject opts;
        Look look;
        bool edges = false;        // it can be resized by its edges
        std::wstring Opt(const wchar_t* key) const;
    };

    // What a view can ask for.
    struct Ctx
    {
        // Option `key` set to `value` ("": its default), saved by the core.
        std::function<void(const wchar_t* key, std::wstring const& value)> option;
        // Something the widget asks of the core ("connect"), with what.
        std::function<void(const wchar_t* what, std::wstring const& value)> act;
        // One of the widget's own brushes by its WinUI name ("AccentFillColorDefaultBrush"): it
        // changes its color by itself. (For what XAML's {ThemeResource} cannot say.)
        std::function<winrt::Microsoft::UI::Xaml::Media::Brush(const wchar_t* name)> brush;
        // It looks different now for a reason of its own (not the pointer, the keyboard, `Show` or
        // `Data`: those are known): the core's picture of it is made again.
        std::function<void()> changed;
    };

    // A kind of widget. Its controls stay 6 DIPs and more off the edges, which resize it.
    struct View
    {
        virtual ~View() = default;
        virtual winrt::Microsoft::UI::Xaml::FrameworkElement Root() = 0;
        // The widget is new or something about it changed. Never writes over what is being typed.
        virtual void Show(Model const& m) = 0;
        // What a service of the core's knows now.
        virtual void Data(winrt::Windows::Data::Json::JsonObject const&) {}
        // Made-up data for its picture in the gallery.
        virtual void Sample() {}
    };

    // One of the app's texts (crates/i18n, `widget_text`), in its language.
    std::wstring Text(const wchar_t* key);

    // A view for `kind`; none: it is not one of these.
    std::unique_ptr<View> MakeView(std::wstring const& kind, Ctx ctx);
    std::unique_ptr<View> MakeSample(Ctx ctx);
    std::unique_ptr<View> MakeBluetooth(Ctx ctx);

    // Serves the core on \\.\pipe\<pipe> until it is gone.
    bool Start(std::wstring const& pipe);
    // One widget with its sample data as a .png with no background (`--widget-picture`).
    struct PictureArgs { std::wstring kind, size = L"m", out, texts, data, accent; bool light = false; double scale = 2; int wait = 600; };
    void MakePicture(PictureArgs const& a);
}
