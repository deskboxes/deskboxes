// The Bluetooth widget: the paired devices, connected ones first, with their battery. Headphones and
// speakers connect and disconnect with a click; the others say how they do.
//
// Small shows one device. Medium and large show them all, as a list or as tiles that light up when
// connected (option "view"), as in Windows' quick settings. The data: crates/desktop/src/widgets/
// bluetooth.rs.
#include "pch.h"
#include "View.h"
#include "../Pipe.h"
#include <winrt/Microsoft.UI.Xaml.Automation.h>

using namespace winrt;
using namespace winrt::Windows::Data::Json;
namespace mux = winrt::Microsoft::UI::Xaml;
namespace muxc = winrt::Microsoft::UI::Xaml::Controls;

namespace dbx::widgets
{
    namespace
    {
        struct Device
        {
            std::wstring id, name, kind, busy;   // busy: "on" (connecting), "off" or ""
            bool connected = false, can = false, failed = false;
            bool over = false;                   // as if pointed at (pictures: they have no pointer)
            int battery = -1;                    // percent; -1: not known
            bool operator==(Device const&) const = default;
        };

        const wchar_t* Glyph(std::wstring const& kind)
        {
            static const std::map<std::wstring, const wchar_t*> g = {
                { L"headphones", L"\xE7F6" }, { L"speaker", L"\xE7F5" }, { L"mouse", L"\xE962" }, { L"keyboard", L"\xE765" },
                { L"gamepad", L"\xE7FC" }, { L"phone", L"\xE8EA" }, { L"pen", L"\xEDC6" }, { L"watch", L"\xE916" }, { L"computer", L"\xE7F8" },
            };
            auto it = g.find(kind);
            return it == g.end() ? L"\xE702" : it->second;
        }

        // Windows' battery signs: 0 to 10 tenths.
        std::wstring BatteryGlyph(int percent)
        {
            int tenth = std::clamp((percent + 5) / 10, 0, 10);
            return std::wstring(1, tenth == 10 ? L'\xE83F' : (wchar_t)(0xE850 + tenth));
        }

        constexpr int kLow = 15;   // a battery this low is marked, percent

        template <class T>
        T Load(std::wstring const& xaml)
        {
            static const std::wstring ns = L" xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" xmlns:x=\"http://schemas.microsoft.com/winfx/2006/xaml\"";
            size_t at = xaml.find_first_of(L" >/", 1);
            return mux::Markup::XamlReader::Load(xaml.substr(0, at) + ns + xaml.substr(at)).as<T>();
        }

        // A device in the list, or as a tile. One element for as long as the device is there: what
        // changes is set on it, so the pointer, the focus and the movement to another place stay whole.
        struct Entry
        {
            Device d;
            bool tile = false, button = false;
            muxc::Grid box{ nullptr };           // what goes in the panel
            muxc::Button press{ nullptr };       // over all of it, when it can be clicked
            muxc::Border face{ nullptr };        // a tile's background
            muxc::FontIcon icon{ nullptr }, cell{ nullptr };
            muxc::TextBlock name{ nullptr }, state{ nullptr }, percent{ nullptr }, action{ nullptr };
            muxc::StackPanel battery{ nullptr };
            muxc::ProgressRing ring{ nullptr };
            bool over = false;
        };

        struct BluetoothView : View
        {
            Ctx ctx;
            muxc::Grid root{ nullptr };
            muxc::ScrollViewer scroll{ nullptr };
            muxc::StackPanel rows{ nullptr };
            muxc::VariableSizedWrapGrid tiles{ nullptr };
            muxc::Grid foot{ nullptr }, one{ nullptr };
            muxc::StackPanel empty{ nullptr };
            muxc::ToggleSwitch power{ nullptr };
            std::vector<std::shared_ptr<Entry>> entries;
            std::vector<Device> devices;
            std::wstring state;                  // "on", "off" or "": this PC has none
            bool known = false, setting = false;
            Model m;
            // Small: its one device.
            muxc::Button oneButton{ nullptr };
            muxc::ProgressRing oneRing{ nullptr }, oneBusy{ nullptr };
            muxc::FontIcon oneIcon{ nullptr };
            muxc::TextBlock oneName{ nullptr }, oneState{ nullptr };
            Device oneDevice;

            explicit BluetoothView(Ctx c) : ctx(std::move(c))
            {
                root = Load<muxc::Grid>(LR"(<Grid>
  <Grid.RowDefinitions><RowDefinition Height="*"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
  <ScrollViewer x:Name="Scroll" VerticalScrollBarVisibility="Auto" HorizontalScrollMode="Disabled">
    <Grid>
      <StackPanel x:Name="Rows" Margin="8,8,8,8"><StackPanel.ChildrenTransitions><TransitionCollection><RepositionThemeTransition IsStaggeringEnabled="False"/></TransitionCollection></StackPanel.ChildrenTransitions></StackPanel>
      <VariableSizedWrapGrid x:Name="Tiles" Margin="12,12,4,4" Orientation="Horizontal" ItemWidth="109" ItemHeight="74" MaximumRowsOrColumns="3"><VariableSizedWrapGrid.ChildrenTransitions><TransitionCollection><RepositionThemeTransition IsStaggeringEnabled="False"/></TransitionCollection></VariableSizedWrapGrid.ChildrenTransitions></VariableSizedWrapGrid>
    </Grid>
  </ScrollViewer>
  <Grid x:Name="Foot" Grid.Row="1" Padding="16,4,12,10" BorderBrush="{ThemeResource DividerStrokeColorDefaultBrush}" BorderThickness="0,1,0,0">
    <Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
    <ToggleSwitch x:Name="Power" MinWidth="0" VerticalAlignment="Center" AutomationProperties.AutomationId="BtPower"/>
    <Button x:Name="Add" Grid.Column="1" Style="{ThemeResource SubtleButtonStyle}" VerticalAlignment="Center" AutomationProperties.AutomationId="BtAdd"><StackPanel Orientation="Horizontal" Spacing="8"><FontIcon Glyph="&#xE710;" FontSize="14"/><TextBlock x:Name="AddText"/></StackPanel></Button>
  </Grid>
  <StackPanel x:Name="Empty" Grid.RowSpan="2" HorizontalAlignment="Center" VerticalAlignment="Center" Spacing="8" Padding="12,0,12,0">
    <FontIcon Glyph="&#xE702;" FontSize="26" Foreground="{ThemeResource TextFillColorSecondaryBrush}"/>
    <TextBlock x:Name="EmptyText" Foreground="{ThemeResource TextFillColorSecondaryBrush}" TextAlignment="Center" TextWrapping="Wrap"/>
    <Button x:Name="EmptyButton" HorizontalAlignment="Center" AutomationProperties.AutomationId="BtEmpty"/>
  </StackPanel>
  <Grid x:Name="One" Grid.RowSpan="2">
    <Button x:Name="OneButton" Style="{ThemeResource SubtleButtonStyle}" Margin="8" Padding="4" HorizontalAlignment="Stretch" VerticalAlignment="Stretch" HorizontalContentAlignment="Stretch" VerticalContentAlignment="Center" AutomationProperties.AutomationId="BtOne">
      <StackPanel HorizontalAlignment="Center">
        <Grid Width="76" Height="76" HorizontalAlignment="Center">
          <ProgressRing x:Name="OneRing" Width="76" Height="76" IsIndeterminate="False" Background="{ThemeResource ControlFillColorSecondaryBrush}"/>
          <ProgressRing x:Name="OneBusy" Width="76" Height="76" IsActive="False"/>
          <FontIcon x:Name="OneIcon" FontSize="28"/>
        </Grid>
        <TextBlock x:Name="OneName" Margin="0,8,0,0" Style="{ThemeResource BodyStrongTextBlockStyle}" HorizontalAlignment="Center" TextTrimming="CharacterEllipsis" TextWrapping="NoWrap" MaxWidth="136"/>
        <TextBlock x:Name="OneState" Style="{ThemeResource CaptionTextBlockStyle}" HorizontalAlignment="Center" TextTrimming="CharacterEllipsis" TextWrapping="NoWrap" MaxWidth="136"/>
      </StackPanel>
    </Button>
  </Grid>
</Grid>)");
                auto find = [&]<class T>(const wchar_t* n, T& to) { to = root.FindName(n).as<T>(); };
                find(L"Scroll", scroll); find(L"Rows", rows); find(L"Tiles", tiles); find(L"Foot", foot); find(L"Empty", empty); find(L"Power", power);
                find(L"One", one); find(L"OneButton", oneButton); find(L"OneRing", oneRing); find(L"OneBusy", oneBusy); find(L"OneIcon", oneIcon); find(L"OneName", oneName); find(L"OneState", oneState);
                power.Toggled([this](auto&&, auto&&) { if (!setting) ctx.act(L"radio", power.IsOn() ? L"1" : L"0"); });
                root.FindName(L"Add").as<muxc::Button>().Click([this](auto&&, auto&&) { ctx.act(L"add", L""); });
                root.FindName(L"EmptyButton").as<muxc::Button>().Click([this](auto&&, auto&&) { if (state == L"off") ctx.act(L"radio", L"1"); else ctx.act(L"add", L""); });
                oneButton.Click([this](auto&&, auto&&) { Press(oneDevice); });
            }

            mux::FrameworkElement Root() override { return root; }

            // Connect, or disconnect. Not while it is at it.
            void Press(Device const& d)
            {
                if (d.can && d.busy.empty()) ctx.act(d.connected ? L"disconnect" : L"connect", d.id);
            }

            std::wstring StateText(Device const& d) const
            {
                if (d.busy == L"on") return Text(L"wBtConnecting");
                if (d.busy == L"off") return Text(L"wBtDisconnecting");
                if (d.failed) return Text(L"wBtFailed");
                if (d.connected) return Text(L"wBtConnected");
                // (One that connects by itself: how. Its state is seen from its color.)
                return Text(d.can ? L"wBtNot" : L"wBtWake");
            }

            // What Narrator says of it.
            std::wstring Said(Device const& d) const
            {
                std::wstring s = d.name + L", " + StateText(d);
                if (d.battery >= 0) s += L", " + Fill(Text(L"wBtBattery"), std::to_wstring(d.battery));
                return s;
            }

            static std::wstring Fill(std::wstring s, std::wstring const& n)
            {
                size_t at = s.find(L"{n}");
                return at == std::wstring::npos ? s : s.replace(at, 3, n);
            }

            std::shared_ptr<Entry> MakeEntry(Device const& d, bool tile)
            {
                auto e = std::make_shared<Entry>();
                e->tile = tile;
                e->button = d.can;
                // (The button lies over it all, clear: its own hover and press colors show through.)
                e->box = Load<muxc::Grid>(tile
                    ? LR"(<Grid Width="101" Height="66" Margin="0,0,8,8">
  <Border x:Name="Face" CornerRadius="6" BorderThickness="1" BorderBrush="{ThemeResource ControlStrokeColorDefaultBrush}"/>
  <Button x:Name="Press" Style="{ThemeResource SubtleButtonStyle}" CornerRadius="6" HorizontalAlignment="Stretch" VerticalAlignment="Stretch"/>
  <Grid Padding="10,9,10,8" IsHitTestVisible="False">
    <Grid.RowDefinitions><RowDefinition Height="*"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
    <FontIcon x:Name="Icon" FontSize="18" HorizontalAlignment="Left" VerticalAlignment="Top"/>
    <ProgressRing x:Name="Ring" Width="16" Height="16" MinWidth="16" MinHeight="16" IsActive="False" HorizontalAlignment="Right" VerticalAlignment="Top"/>
    <StackPanel x:Name="Battery" Orientation="Horizontal" Spacing="3" HorizontalAlignment="Right" VerticalAlignment="Top"><FontIcon x:Name="Cell" FontSize="14"/><TextBlock x:Name="Percent" FontSize="12"/></StackPanel>
    <TextBlock x:Name="Name" Grid.Row="1" FontSize="12" TextTrimming="CharacterEllipsis"/>
  </Grid>
</Grid>)"
                    : LR"(<Grid Height="48" Margin="0,0,0,2">
  <Button x:Name="Press" Style="{ThemeResource SubtleButtonStyle}" CornerRadius="4" HorizontalAlignment="Stretch" VerticalAlignment="Stretch"/>
  <Grid Padding="8,0,8,0" ColumnSpacing="12" IsHitTestVisible="False">
    <Grid.ColumnDefinitions><ColumnDefinition Width="24"/><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
    <FontIcon x:Name="Icon" FontSize="20"/>
    <StackPanel Grid.Column="1" VerticalAlignment="Center"><TextBlock x:Name="Name" TextTrimming="CharacterEllipsis"/><TextBlock x:Name="State" Style="{ThemeResource CaptionTextBlockStyle}" TextTrimming="CharacterEllipsis" TextWrapping="NoWrap"/></StackPanel>
    <StackPanel x:Name="Battery" Grid.Column="2" Orientation="Horizontal" Spacing="4" VerticalAlignment="Center"><FontIcon x:Name="Cell" FontSize="16"/><TextBlock x:Name="Percent" FontSize="12"/></StackPanel>
    <TextBlock x:Name="Action" Grid.Column="2" FontSize="12" VerticalAlignment="Center" Foreground="{ThemeResource AccentTextFillColorPrimaryBrush}" Visibility="Collapsed"/>
    <ProgressRing x:Name="Ring" Grid.Column="2" Width="18" Height="18" MinWidth="16" MinHeight="16" IsActive="False" VerticalAlignment="Center"/>
  </Grid>
</Grid>)");
                auto get = [&]<class T>(const wchar_t* n, T& to) { to = e->box.FindName(n).try_as<T>(); };
                get(L"Press", e->press); get(L"Face", e->face); get(L"Icon", e->icon); get(L"Cell", e->cell); get(L"Name", e->name); get(L"State", e->state);
                get(L"Percent", e->percent); get(L"Action", e->action); get(L"Battery", e->battery); get(L"Ring", e->ring);
                std::weak_ptr<Entry> weak = e;
                e->press.Click([this, weak](auto&&, auto&&) { if (auto e = weak.lock()) Press(e->d); });
                // Pointed at, a row says what a click does.
                auto over = [this, weak](bool on) { return [this, weak, on](auto&&, auto&&) { if (auto e = weak.lock()) { e->over = on; Paint(*e); } }; };
                e->press.PointerEntered(over(true));
                e->press.PointerExited(over(false));
                e->press.PointerCaptureLost(over(false));
                return e;
            }

            static void Seen(mux::UIElement const& e, bool on) { if (e) e.Visibility(on ? mux::Visibility::Visible : mux::Visibility::Collapsed); }

            void Paint(Entry& e)
            {
                auto const& d = e.d;
                bool lit = e.tile && d.connected;
                auto main = ctx.brush(lit ? L"TextOnAccentFillColorPrimaryBrush" : d.connected ? L"TextFillColorPrimaryBrush" : L"TextFillColorSecondaryBrush");
                auto low = d.battery >= 0 && d.battery <= kLow && !lit ? ctx.brush(L"SystemFillColorCriticalBrush") : lit ? main : ctx.brush(L"TextFillColorSecondaryBrush");
                e.icon.Glyph(Glyph(d.kind));
                e.icon.Foreground(main);
                e.name.Text(d.name);
                e.name.Foreground(main);
                if (e.state)
                {
                    e.state.Text(StateText(d));
                    e.state.Foreground(d.failed ? ctx.brush(L"SystemFillColorCriticalBrush") : ctx.brush(L"TextFillColorSecondaryBrush"));
                }
                bool busy = !d.busy.empty(), says = e.action && (e.over || d.over) && d.can && !busy;
                e.ring.IsActive(busy);
                Seen(e.ring, busy);
                if (lit) e.ring.Foreground(main); else e.ring.ClearValue(muxc::Control::ForegroundProperty());
                Seen(e.battery, d.battery >= 0 && !busy && !says);
                if (d.battery >= 0)
                {
                    e.cell.Glyph(BatteryGlyph(d.battery));
                    e.percent.Text(std::to_wstring(d.battery) + L"%");
                    e.cell.Foreground(low);
                    e.percent.Foreground(low);
                }
                if (e.action)
                {
                    e.action.Text(Text(d.connected ? L"wBtDisconnect" : L"wBtConnect"));
                    Seen(e.action, says);
                }
                if (e.face) e.face.Background(ctx.brush(lit ? L"AccentFillColorDefaultBrush" : L"ControlFillColorDefaultBrush"));
                // (One that cannot be clicked is no button, for Narrator either: it is read as its texts.)
                Seen(e.press, d.can);
                mux::Automation::AutomationProperties::SetName(e.press, Said(d));
                mux::Automation::AutomationProperties::SetHelpText(e.press, Text(d.connected ? L"wBtDisconnect" : L"wBtConnect"));
                // A tile has no room for what its device is doing.
                muxc::ToolTipService::SetToolTip(e.box, e.tile ? box_value(Said(d)) : nullptr);
            }

            void PaintOne()
            {
                Device const* d = nullptr;
                auto chosen = m.Opt(L"device");
                for (auto const& x : devices) if (x.id == chosen) d = &x;
                if (!d && !devices.empty()) d = &devices.front();
                if (!d) return;
                oneDevice = *d;
                auto main = ctx.brush(d->connected ? L"TextFillColorPrimaryBrush" : L"TextFillColorSecondaryBrush");
                oneIcon.Glyph(Glyph(d->kind));
                oneIcon.Foreground(main);
                oneName.Text(d->name);
                oneName.Foreground(main);
                // (A ring says little without its number.)
                oneState.Text(d->battery >= 0 && d->connected && d->busy.empty() ? Fill(Text(L"wBtBattery"), std::to_wstring(d->battery)) : StateText(*d));
                oneState.Foreground(d->failed ? ctx.brush(L"SystemFillColorCriticalBrush") : ctx.brush(L"TextFillColorSecondaryBrush"));
                bool busy = !d->busy.empty();
                oneRing.Value(d->battery >= 0 ? d->battery : 0);
                Seen(oneRing, !busy);
                if (d->battery >= 0 && d->battery <= kLow) oneRing.Foreground(ctx.brush(L"SystemFillColorCriticalBrush"));
                else oneRing.ClearValue(muxc::Control::ForegroundProperty());
                oneBusy.IsActive(busy);
                Seen(oneBusy, busy);
                // (Not a button when it cannot be clicked, but looking the same.)
                oneButton.IsHitTestVisible(d->can);
                oneButton.IsTabStop(d->can);
                mux::Automation::AutomationProperties::SetName(oneButton, Said(*d));
                mux::Automation::AutomationProperties::SetHelpText(oneButton, d->can ? Text(d->connected ? L"wBtDisconnect" : L"wBtConnect") : L"");
            }

            // Everything as it is now.
            void Paint()
            {
                bool isSmall = m.size == L"s", isLarge = m.size == L"l", asTiles = m.Opt(L"view") == L"tiles";
                bool some = state == L"on" && !devices.empty();
                // (Not known yet: nothing is said, it is a moment.)
                Seen(empty, known && !some);
                if (!some)
                {
                    root.FindName(L"EmptyText").as<muxc::TextBlock>().Text(Text(state.empty() ? L"wBtMissing" : state == L"off" ? L"wBtOff" : L"wBtNone"));
                    auto b = root.FindName(L"EmptyButton").as<muxc::Button>();
                    b.Content(box_value(Text(state == L"off" ? L"wBtTurnOn" : L"wBtAdd")));
                    Seen(b, !state.empty());
                }
                Seen(one, some && isSmall);
                Seen(scroll, some && !isSmall);
                Seen(rows, !asTiles);
                Seen(tiles, asTiles);
                Seen(foot, some && isLarge);
                setting = true;
                power.IsOn(state == L"on");
                setting = false;
                power.OnContent(box_value(Text(L"wBluetooth")));
                power.OffContent(box_value(Text(L"wBluetooth")));
                root.FindName(L"AddText").as<muxc::TextBlock>().Text(Text(L"wBtAdd"));
                if (some && isSmall) PaintOne();
                if (isSmall) { PutIn({}, asTiles); return; }
                PutIn(devices, asTiles);
            }

            // The entries for these devices, in their order; those there already are kept.
            void PutIn(std::vector<Device> const& want, bool asTiles)
            {
                muxc::Panel panel = asTiles ? tiles.as<muxc::Panel>() : rows.as<muxc::Panel>();
                std::vector<std::shared_ptr<Entry>> next;
                for (auto const& d : want)
                {
                    std::shared_ptr<Entry> e;
                    for (auto const& x : entries) if (x->d.id == d.id && x->tile == asTiles) e = x;
                    if (!e) e = MakeEntry(d, asTiles);
                    e->d = d;
                    next.push_back(e);
                }
                for (auto const& e : entries)
                    if (std::find(next.begin(), next.end(), e) == next.end())
                        for (muxc::Panel p : { tiles.as<muxc::Panel>(), rows.as<muxc::Panel>() })
                            if (uint32_t i = 0; p.Children().IndexOf(e->box, i)) p.Children().RemoveAt(i);
                for (uint32_t i = 0; i < next.size(); ++i)
                {
                    uint32_t at = 0;
                    if (panel.Children().IndexOf(next[i]->box, at))
                    {
                        if (at != i) panel.Children().Move(at, i);
                    }
                    else panel.Children().InsertAt(i, next[i]->box);
                }
                entries = std::move(next);
                for (auto const& e : entries) Paint(*e);
            }

            void Show(Model const& now) override
            {
                m = now;
                Paint();
            }

            void Data(JsonObject const& o) override
            {
                state = Str(o, L"power");
                known = Bool(o, L"known");
                devices.clear();
                for (auto const& v : o.GetNamedArray(L"devices", JsonArray()))
                {
                    auto d = v.GetObject();
                    Device x;
                    x.id = Str(d, L"id"); x.name = Str(d, L"name"); x.kind = Str(d, L"kind"); x.busy = Str(d, L"busy");
                    x.connected = Bool(d, L"connected"); x.can = Bool(d, L"can"); x.failed = Bool(d, L"failed"); x.over = Bool(d, L"over");
                    x.battery = (int)Number(d, L"battery", -1);
                    devices.push_back(std::move(x));
                }
                Paint();
            }

            void Sample() override
            {
                JsonObject o;
                JsonObject::TryParse(LR"({"power":"on","known":true,"devices":[
                    {"id":"1","name":"WH-1000XM5","kind":"headphones","connected":true,"battery":80,"can":true},
                    {"id":"2","name":"MX Master 3S","kind":"mouse","connected":true,"battery":60},
                    {"id":"3","name":"Xbox Controller","kind":"gamepad","connected":false}]})", o);
                Data(o);
            }
        };
    }

    std::unique_ptr<View> MakeBluetooth(Ctx ctx) { return std::make_unique<BluetoothView>(std::move(ctx)); }
}
