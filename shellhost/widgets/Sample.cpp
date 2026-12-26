// A widget for tests only (kind "sample", in no gallery): a button that counts, a text, a switch and
// a list, each kept as an option by the core. tools/checks/winui.py presses them.
#include "pch.h"
#include "View.h"

using namespace winrt;
namespace mux = winrt::Microsoft::UI::Xaml;
namespace muxc = winrt::Microsoft::UI::Xaml::Controls;

namespace dbx::widgets
{
    namespace
    {
        struct SampleView : View
        {
            Ctx ctx;
            mux::FrameworkElement root{ nullptr };
            muxc::Button count{ nullptr };
            muxc::TextBox text{ nullptr };
            muxc::ToggleSwitch on{ nullptr };
            muxc::ListView list{ nullptr };
            int n = 0;
            bool showing = false;

            explicit SampleView(Ctx c) : ctx(std::move(c))
            {
                root = mux::Markup::XamlReader::Load(LR"(
<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" Padding="16" RowSpacing="8">
  <Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/><RowDefinition Height="*"/></Grid.RowDefinitions>
  <TextBlock Text="Sample" Style="{ThemeResource BodyStrongTextBlockStyle}" Foreground="{ThemeResource TextFillColorPrimaryBrush}"/>
  <StackPanel Grid.Row="1" Orientation="Horizontal" Spacing="12">
    <Button x:Name="Count" AutomationProperties.AutomationId="SampleCount" Style="{ThemeResource AccentButtonStyle}"/>
    <ToggleSwitch x:Name="On" AutomationProperties.AutomationId="SampleOn" AutomationProperties.Name="Switch" MinWidth="0" OnContent="" OffContent=""/>
  </StackPanel>
  <TextBox x:Name="Words" Grid.Row="2" AutomationProperties.AutomationId="SampleText" AutomationProperties.Name="Text"/>
  <ListView x:Name="List" Grid.Row="3" AutomationProperties.AutomationId="SampleList" AutomationProperties.Name="Rows" SelectionMode="None"/>
</Grid>)").as<mux::FrameworkElement>();
                count = root.FindName(L"Count").as<muxc::Button>();
                text = root.FindName(L"Words").as<muxc::TextBox>();
                on = root.FindName(L"On").as<muxc::ToggleSwitch>();
                list = root.FindName(L"List").as<muxc::ListView>();
                for (int i = 1; i <= 30; ++i) list.Items().Append(box_value(L"Row " + to_hstring(i)));
                count.Click([this](auto&&, auto&&) { Count(n + 1); ctx.option(L"n", std::to_wstring(n)); });
                on.Toggled([this](auto&&, auto&&) { if (!showing) ctx.option(L"on", on.IsOn() ? L"1" : L""); });
                // (Saved when it is left, as a note is.)
                text.LostFocus([this](auto&&, auto&&) { ctx.option(L"text", std::wstring(text.Text())); });
                Count(0);
            }

            void Count(int v)
            {
                n = v;
                count.Content(box_value(L"Clicked " + to_hstring(n)));
            }

            mux::FrameworkElement Root() override { return root; }

            void Show(Model const& m) override
            {
                showing = true;
                auto v = m.Opt(L"n");
                Count(v.empty() ? 0 : _wtoi(v.c_str()));
                on.IsOn(m.Opt(L"on") == L"1");
                if (text.FocusState() == mux::FocusState::Unfocused) text.Text(m.Opt(L"text"));
                bool isSmall = m.size == L"s", isLarge = m.size == L"l";
                text.Visibility(isSmall ? mux::Visibility::Collapsed : mux::Visibility::Visible);
                list.Visibility(isLarge ? mux::Visibility::Visible : mux::Visibility::Collapsed);
                showing = false;
            }

            void Sample() override
            {
                Count(3);
                text.Text(L"Typed here");
            }
        };
    }

    std::unique_ptr<View> MakeSample(Ctx ctx) { return std::make_unique<SampleView>(std::move(ctx)); }
}
