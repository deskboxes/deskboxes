#pragma once
#include "App.xaml.g.h"

extern std::function<void()> g_onLaunched;

namespace winrt::SpikeWidgets::implementation
{
    struct App : AppT<App>
    {
        App();
        void OnLaunched(Microsoft::UI::Xaml::LaunchActivatedEventArgs const&);
    };
}
