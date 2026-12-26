#include "pch.h"
#include "App.xaml.h"

std::function<void()> g_onLaunched;
void Say(const wchar_t* f, ...);

namespace winrt::SpikeWidgets::implementation
{
    App::App()
    {
        UnhandledException([](auto&&, Microsoft::UI::Xaml::UnhandledExceptionEventArgs const& e) {
            Say(L"XAML unhandled 0x%08X: %s", (uint32_t)e.Exception(), e.Message().c_str());
        });
    }
    void App::OnLaunched(Microsoft::UI::Xaml::LaunchActivatedEventArgs const&) { if (g_onLaunched) g_onLaunched(); }
}
