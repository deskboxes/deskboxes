// The settings window: WinUI 3 with a real Mica backdrop, laid out like Windows Settings (pages
// in a navigation pane; cards with a label on the left and the control on the right). Built from a XAML string so theme
// resources follow light/dark; events are wired by element name. All values live in the core;
// every change is sent back at once and applied live on the desktop.

#include "pch.h"
#include "Settings.h"
#include "Ipc.h"
#include "Log.h"
#include <algorithm>
#include <cmath>
#include <limits>
#include <dwmapi.h>

namespace mux = winrt::Microsoft::UI::Xaml;
namespace muxc = winrt::Microsoft::UI::Xaml::Controls;
using namespace winrt::Windows::Data::Json;

namespace dbx
{
    namespace
    {
        struct State
        {
            mux::Window window{ nullptr };
            HWND hwnd = nullptr;
            JsonObject data{ nullptr };
            std::function<void(JsonObject)> send;
            bool wiring = false; // building the content: control events are not user changes
            std::wstring page = L"home";    // shown page (navigation tag)
            std::wstring builtPage;          // page of the content now in the window
            // Pages visited before (`back`) and gone back from (`forward`): the mouse's back and
            // forward buttons, Alt+Left and Alt+Right move through them, as in Windows' Settings.
            std::vector<std::wstring> back, forward;
            bool historyMove = false;        // a page switch made by GoBack/GoForward
            std::set<long long> expanded;    // box groups open on the Boxes page
            std::wstring focusExp;           // a group (or card) to bring into view on the next build
            std::set<long long> wexpanded;   // widget groups open on the Widgets page
            std::wstring eventDate;          // the new event's day, from a calendar day's "Add event"
            // A widget's place being looked for: the widget, the words and the places found.
            double placeFor = 0;
            std::wstring placeText;
            std::vector<std::wstring> placeList;
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer placeTimer{ nullptr };
            bool lookOpen = false;           // the Look entry is open in the navigation
            std::wstring lastSig;            // the data last built, without the download progress
            std::wstring shownXaml;          // the shown page's markup (standalone), see Refresh
            std::wstring stringsSig;         // the strings it was built with (a new language: build anew)
            std::map<std::wstring, std::wstring> strs;  // the strings, escaped for markup (see Str)
            bool strsOk = false;             // `strs` is made from the strings in `data`
            mux::FrameworkElement movedNames{ nullptr };
            bool moved = false;              // cards moved in from another XAML document (see Refresh)
            bool changedMeanwhile = false;   // the data changed while a page was being switched (see Update)
            // A page switch waiting for the old page to fade out (kept here: a timer nothing
            // holds is released at once and never ticks).
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer switchTimer{ nullptr };
            // Finding a setting (the box at the top of the navigation): every page's cards and
            // headings, gathered by building the pages' text once (`indexing`).
            struct Entry { std::wstring page, title, desc; bool isPage = false; };
            std::vector<Entry> index;
            bool indexing = false;
            std::wstring indexPage;
            std::vector<Entry> hits;          // the suggestions shown, in their order
            std::wstring findTitle;           // a card to bring into view once its page is shown
            int findTries = 0;
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer findTimer{ nullptr };
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer flashTimer{ nullptr };
            std::function<void()> flashEnd;   // gives the outlined card its own border back
        };
        State g;

        // Tests (DBX_SETTINGS_TIMING=1): what took how long is logged.
        bool Timing()
        {
            static const bool on = GetEnvironmentVariableW(L"DBX_SETTINGS_TIMING", nullptr, 0) != 0;
            return on;
        }

        // Stands for a "{" that a text of the user's starts with, until the markup is read
        // (LoadXaml): at the start of an attribute XAML takes it for a markup extension, and the
        // page with it ("{Games" for a box's title) could not be read at all. A noncharacter: no
        // text has it.
        constexpr wchar_t kBrace = L'\xFDD0';

        // `s` with what XML needs escaped. What XML cannot have at all (control characters, half
        // of a surrogate pair) is left out: one in a file's name, and no page could be read.
        std::wstring EscXml(const std::wstring& s)
        {
            std::wstring o;
            o.reserve(s.size());
            for (size_t i = 0; i < s.size(); i++)
            {
                wchar_t c = s[i];
                switch (c)
                {
                case L'&': o += L"&amp;"; break;
                case L'<': o += L"&lt;"; break;
                case L'>': o += L"&gt;"; break;
                case L'"': o += L"&quot;"; break;
                default:
                    if (IS_HIGH_SURROGATE(c) && i + 1 < s.size() && IS_LOW_SURROGATE(s[i + 1])) { o += c; o += s[++i]; }
                    else if ((c >= 0x20 || c == L'\t' || c == L'\n' || c == L'\r') && !(c >= 0xD800 && c <= 0xDFFF) && c < 0xFFFE && c != kBrace) o += c;
                }
            }
            return o;
        }

        // A text that is not ours (a title, a path, what was typed), for markup.
        std::wstring Esc(const std::wstring& s)
        {
            std::wstring o = EscXml(s);
            if (!o.empty() && o[0] == L'{') o[0] = kBrace;
            return o;
        }

        // Esc's text back (for showing it outside XAML markup, and for comparing).
        std::wstring Unesc(std::wstring s)
        {
            std::replace(s.begin(), s.end(), kBrace, L'{');
            const std::pair<const wchar_t*, const wchar_t*> ents[] = { { L"&lt;", L"<" }, { L"&gt;", L">" }, { L"&quot;", L"\"" }, { L"&apos;", L"'" }, { L"&amp;", L"&" } };
            for (auto const& [from, to] : ents)
                for (size_t i = s.find(from); i != std::wstring::npos; i = s.find(from, i + wcslen(to)))
                    s.replace(i, wcslen(from), to);
            return s;
        }

        // The elements of `xaml`; throws when it cannot be read.
        mux::FrameworkElement LoadXaml(std::wstring const& xaml)
        {
            std::wstring x;
            x.reserve(xaml.size() + 16);
            for (size_t i = 0; i < xaml.size(); i++)
            {
                if (xaml[i] != kBrace) { x += xaml[i]; continue; }
                // ("{}" before it: what follows is no markup extension.)
                bool starts = i > 1 && xaml[i - 1] == L'"' && xaml[i - 2] == L'=';
                x += starts ? L"{}{" : L"{";
            }
            return mux::Markup::XamlReader::Load(x).as<mux::FrameworkElement>();
        }

        // A string of the core's table, escaped for markup. Read out of the JSON once per table (a
        // page asks for a hundred; the search index for every page's).
        std::wstring Str(const wchar_t* key)
        {
            if (!g.strsOk)
            {
                g.strs.clear();
                for (auto const& kv : g.data.GetNamedObject(L"strings", JsonObject()))
                    if (kv.Value().ValueType() == JsonValueType::String)
                        g.strs.emplace(kv.Key().c_str(), EscXml(std::wstring(kv.Value().GetString().c_str())));  // (no text of ours starts with a "{" but one Fill fills in)
                g.strsOk = true;
            }
            auto it = g.strs.find(key);
            return it != g.strs.end() ? it->second : Esc(key);
        }

        std::wstring Num(double v)
        {
            wchar_t b[32]; swprintf_s(b, L"%g", v); return b;
        }

        // ------------------------------------------------------------ shared pieces
        // Every page is made of these (docs/SETTINGS-DESIGN.md). Sizes are in DIPs.
        constexpr int kCtlW = 260;       // a list, a text field; a slider and its value together

        // A card of a setting gives its controls the card's title as their name (and its
        // description as their help text), for Narrator.
        std::wstring NameControls(std::wstring x, const std::wstring& title, const std::wstring& help)
        {
            for (const wchar_t* tag : { L"<ToggleSwitch ", L"<ComboBox ", L"<Slider ", L"<TextBox ", L"<NumberBox ", L"<AutoSuggestBox " })
                for (size_t i = x.find(tag); i != std::wstring::npos; i = x.find(tag, i + 1))
                {
                    std::wstring el = x.substr(i, x.find(L'>', i) - i), add;
                    if (el.find(L"AutomationProperties.Name") == std::wstring::npos) add += L"AutomationProperties.Name=\"" + title + L"\" ";
                    if (!help.empty()) add += L"AutomationProperties.HelpText=\"" + help + L"\" ";
                    x.insert(i + wcslen(tag), add);
                }
            for (size_t i = x.find(L"<Button "); i != std::wstring::npos; i = x.find(L"<Button ", i + 1))
                if (x.substr(i, x.find(L'>', i) - i).find(L"AutomationProperties.") == std::wstring::npos)
                    x.insert(i + 8, L"AutomationProperties.HelpText=\"" + title + L"\" ");
            return x;
        }

        // One settings card: optional glyph, title and description on the left, control right (on
        // a narrow page a wide control goes under the text, see Reflow).
        // `descName`: the description's name, so a new one is set in place (see SyncValues).
        std::wstring Card(const std::wstring& glyph, const std::wstring& title, const std::wstring& desc, const std::wstring& control, const std::wstring& descName = L"")
        {
            if (g.indexing) g.index.push_back({ g.indexPage, Unesc(title), Unesc(desc) });
            bool wide = false;
            for (const wchar_t* tag : { L"<ComboBox ", L"<Slider ", L"<TextBox ", L"<AutoSuggestBox ", L"<NumberBox " }) wide |= control.find(tag) != std::wstring::npos;
            size_t buttons = 0;
            for (size_t i = control.find(L"<Button "); i != std::wstring::npos; i = control.find(L"<Button ", i + 1)) buttons++;
            std::wstring x = L"<Border Style=\"{StaticResource DbxCardStyle}\"><Grid" + std::wstring(wide || buttons > 2 ? L" Tag=\"CardW\"" : control.find(L" MinWidth=\"120\"") != std::wstring::npos ? L" Tag=\"CardB\"" : L"") +
                             L" ColumnSpacing=\"16\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                             L"<Grid.RowDefinitions><RowDefinition Height=\"*\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>";
            if (!glyph.empty()) x += L"<FontIcon Glyph=\"" + glyph + L"\" FontSize=\"20\" Margin=\"2,0,4,0\" VerticalAlignment=\"Center\"/>";
            x += L"<StackPanel Grid.Column=\"1\" VerticalAlignment=\"Center\"><TextBlock Text=\"" + title + L"\" TextWrapping=\"Wrap\"/>";
            if (!desc.empty() || !descName.empty())
                x += L"<TextBlock" + (descName.empty() ? std::wstring() : L" x:Name=\"" + descName + L"\"") + L" Text=\"" + desc + L"\" Style=\"{StaticResource DbxCaptionTextStyle}\"/>";
            x += L"</StackPanel><Grid Grid.Column=\"2\" VerticalAlignment=\"Center\" HorizontalAlignment=\"Right\">" + NameControls(control, title, descName.empty() ? desc : std::wstring()) + L"</Grid></Grid></Border>";
            return x;
        }

        std::wstring Section(const std::wstring& title)
        {
            if (g.indexing) g.index.push_back({ g.indexPage, Unesc(title), L"" });
            return L"<TextBlock Text=\"" + title + L"\" Style=\"{StaticResource DbxSectionTextStyle}\" AutomationProperties.HeadingLevel=\"Level2\"/>";
        }

        std::wstring Sel(bool on) { return on ? L" IsSelected=\"True\"" : L""; }

        // A list's row. (A long one ends in an ellipsis, with the whole text as its tooltip.)
        std::wstring Opt(const std::wstring& tag, const std::wstring& text, bool sel)
        {
            if (text.size() <= 30) return L"<ComboBoxItem Tag=\"" + tag + L"\"" + Sel(sel) + L" Content=\"" + text + L"\"/>";
            return L"<ComboBoxItem Tag=\"" + tag + L"\"" + Sel(sel) + L" AutomationProperties.Name=\"" + text + L"\" ToolTipService.ToolTip=\"" + text +
                   L"\"><TextBlock Text=\"" + text + L"\" TextTrimming=\"CharacterEllipsis\"/></ComboBoxItem>";
        }

        std::wstring ComboOf(const std::wstring& name, const std::wstring& items)
        {
            return L"<ComboBox x:Name=\"" + name + L"\" Width=\"" + std::to_wstring(kCtlW) + L"\" HorizontalAlignment=\"Right\">" + items + L"</ComboBox>";
        }

        // A list of (tag, text) choices, `cur` picked.
        std::wstring Combo(const std::wstring& name, const std::wstring& cur, std::initializer_list<std::pair<const wchar_t*, std::wstring>> items)
        {
            std::wstring x;
            for (auto const& [tag, text] : items) x += Opt(tag, text, cur == tag);
            return ComboOf(name, x);
        }

        std::wstring TextField(const std::wstring& name, const std::wstring& text, const std::wstring& hint = L"")
        {
            return L"<TextBox x:Name=\"" + name + L"\" Text=\"" + text + L"\" Width=\"" + std::to_wstring(kCtlW) + L"\"" + (hint.empty() ? std::wstring() : L" PlaceholderText=\"" + hint + L"\"") + L"/>";
        }

        std::wstring Btn(const std::wstring& name, const std::wstring& text, bool enabled = true, bool accent = false)
        {
            return L"<Button x:Name=\"" + name + L"\" Content=\"" + text + L"\" MinWidth=\"120\"" + (accent ? L" Style=\"{StaticResource AccentButtonStyle}\"" : L"") + (enabled ? L"" : L" IsEnabled=\"False\"") + L"/>";
        }

        // A button that adds something, under the list it adds to.
        std::wstring AddButton(const std::wstring& name, const std::wstring& text, bool enabled = true)
        {
            return L"<Button x:Name=\"" + name + L"\" Margin=\"0,4,0,0\" AutomationProperties.Name=\"" + text + L"\"" + (enabled ? L"" : L" IsEnabled=\"False\"") +
                   L"><StackPanel Orientation=\"Horizontal\" Spacing=\"8\"><FontIcon Glyph=\"&#xE710;\" FontSize=\"14\"/><TextBlock Text=\"" + text + L"\"/></StackPanel></Button>";
        }

        std::wstring Caption(const std::wstring& text, const wchar_t* margin = L"1,4,0,0")
        {
            return L"<TextBlock Text=\"" + text + L"\" Style=\"{StaticResource DbxCaptionTextStyle}\" Margin=\"" + margin + L"\"/>";
        }

        // A color's row in a list, with its swatch.
        struct Swatch { std::wstring tag, mark, text; };
        std::wstring Dot(const std::wstring& fill) { return L"<Ellipse Width=\"14\" Height=\"14\" Fill=\"" + fill + L"\" Stroke=\"{ThemeResource ControlStrongStrokeColorDefaultBrush}\" StrokeThickness=\"1\"/>"; }
        std::wstring Mark(const wchar_t* glyph) { return L"<FontIcon Glyph=\"" + std::wstring(glyph) + L"\" FontSize=\"14\"/>"; }

        // A color: the rows, then any color ("custom"); the picker's button, left of the list, is
        // shown while that is picked (see WireColor).
        std::wstring ColorField(const std::wstring& name, const std::wstring& cur, std::vector<Swatch> const& rows)
        {
            std::wstring x;
            bool known = cur.empty() || cur[0] != L'#';
            auto row = [&](Swatch const& s, bool sel)
            {
                x += L"<ComboBoxItem Tag=\"" + s.tag + L"\"" + Sel(sel) + L" AutomationProperties.Name=\"" + s.text + L"\"" + (s.text.size() > 26 ? L" ToolTipService.ToolTip=\"" + s.text + L"\"" : std::wstring()) +
                     L"><Grid ColumnSpacing=\"10\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>" + s.mark + L"<TextBlock Grid.Column=\"1\" Text=\"" + s.text + L"\" TextTrimming=\"CharacterEllipsis\"/></Grid></ComboBoxItem>";
            };
            for (auto const& s : rows)
            {
                bool sel = _wcsicmp(s.tag.c_str(), cur.c_str()) == 0;
                known |= sel;
                row(s, sel);
            }
            row({ L"custom", Mark(L"&#xE790;"), Str(L"selCustom") }, !known);
            return L"<Grid ColumnSpacing=\"8\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"32\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions><Button x:Name=\"" + name +
                   L"Btn\" Padding=\"0\" Width=\"32\" Height=\"32\" Visibility=\"Collapsed\" ToolTipService.ToolTip=\"" + Str(L"selPick") + L"\" AutomationProperties.Name=\"" + Str(L"selPick") +
                   L"\"><Border x:Name=\"" + name + L"Sw\" Width=\"18\" Height=\"18\" CornerRadius=\"4\"/></Button><Grid Grid.Column=\"1\">" + ComboOf(name, x) + L"</Grid></Grid>";
        }

        // The boxes' colors, as rows.
        std::vector<Swatch> BoxSwatches()
        {
            std::vector<Swatch> v;
            for (auto const& c : g.data.GetNamedArray(L"colors", JsonArray()))
            {
                auto o = c.GetObject();
                std::wstring rgb = o.GetNamedString(L"rgb").c_str();
                v.push_back({ rgb, Dot(rgb), Esc(std::wstring(o.GetNamedString(L"name").c_str())) });
            }
            return v;
        }

        // Bright colors that read on glass and wallpaper (texts, accents, marks).
        void AddBright(std::vector<Swatch>& v)
        {
            static const std::pair<const wchar_t*, const wchar_t*> kColors[] = {
                { L"#FFFFFF", L"tcWhite" }, { L"#000000", L"tcBlack" }, { L"#FFF1D6", L"tcCream" }, { L"#8CCBFF", L"tcSky" }, { L"#7FE8C0", L"tcMint" },
                { L"#FFE066", L"tcLemon" }, { L"#FFB38A", L"tcPeach" }, { L"#FF7B72", L"tcCoral" }, { L"#FF9ACB", L"tcRose" }, { L"#C9A8FF", L"tcLilac" } };
            for (auto const& [rgb, key] : kColors) v.push_back({ rgb, Dot(rgb), Str(key) });
        }

        Swatch AutoSwatch() { return { L"", Mark(L"&#xE790;"), Str(L"colorAuto") }; }

        // A box's color: Automatic, then the box colors.
        std::wstring ColorBox(const std::wstring& name, const std::wstring& current)
        {
            auto v = BoxSwatches();
            v.insert(v.begin(), AutoSwatch());
            return ColorField(name, current, v);
        }

        // A text or accent color: Automatic, then the bright colors.
        std::wstring PaletteBox(const std::wstring& name, const std::wstring& current)
        {
            std::vector<Swatch> v{ AutoSwatch() };
            AddBright(v);
            return ColorField(name, current, v);
        }

        // Tint choices: for all boxes ("" = none) or one box ("" = as all boxes, "off" = none).
        std::wstring TintBox(const std::wstring& name, const std::wstring& cur, bool perBox)
        {
            std::vector<Swatch> v;
            if (perBox) v.push_back({ L"", Mark(L"&#xE8EE;"), Str(L"tintAll") });
            v.push_back({ perBox ? L"off" : L"", Mark(L"&#xE738;"), Str(L"tintNone") });
            v.push_back({ L"box", Mark(L"&#xE8A9;"), Str(L"tintBox") });
            for (auto& c : BoxSwatches()) v.push_back(c);
            return ColorField(name, cur, v);
        }

        // The selection's colors: gray, the accent, the box's, the bright ones.
        std::wstring SelColorBox(const std::wstring& name, const std::wstring& cur, bool same)
        {
            std::vector<Swatch> v;
            if (same) v.push_back({ L"same", Mark(L"&#xE8EE;"), Str(L"selSame") });
            v.push_back({ L"", Dot(L"#FF9A9A9A"), Str(L"selGray") });
            v.push_back({ L"accent", Dot(L"{ThemeResource SystemAccentColor}"), Str(L"outlineAccent") });
            v.push_back({ L"box", Mark(L"&#xE8A9;"), Str(L"tintBox") });
            AddBright(v);
            return ColorField(name, cur, v);
        }

        // A number: a reset button (shown while it is not the default), the value with its unit
        // ("60%", "8 px") and a slider. What is in the label and the default is kept out of the
        // markup (as is whether it can be used), so a drag never makes the cards anew (see
        // Refresh). Wired by OnSlider.
        struct NumInfo { double def = 0; std::wstring unit; bool enabled = true; };
        std::map<std::wstring, NumInfo> g_nums;
        std::wstring NumSlider(const std::wstring& name, double value, double mn, double mx, double step, const wchar_t* unit, double def, bool enabled = true)
        {
            g_nums[name] = { def, unit, enabled };
            return L"<Grid x:Name=\"" + name + L"Row\" ColumnSpacing=\"8\" Width=\"" + std::to_wstring(kCtlW + 40) + L"\" HorizontalAlignment=\"Right\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"32\"/><ColumnDefinition Width=\"48\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                   L"<Button Style=\"{StaticResource DbxIconButtonStyle}\" Visibility=\"Collapsed\" ToolTipService.ToolTip=\"" + Str(L"resetDefault") + L"\" AutomationProperties.Name=\"" + Str(L"resetDefault") +
                   L"\"><FontIcon Glyph=\"&#xE777;\" FontSize=\"14\"/></Button>"
                   L"<TextBlock Grid.Column=\"1\" VerticalAlignment=\"Center\" TextAlignment=\"Right\" AutomationProperties.AccessibilityView=\"Raw\"/>"
                   L"<Slider x:Name=\"" + name + L"\" Grid.Column=\"2\" Minimum=\"" + Num(mn) + L"\" Maximum=\"" + Num(mx) + L"\" StepFrequency=\"" + Num(step) + L"\" SmallChange=\"" + Num(step) +
                   L"\" SnapsTo=\"StepValues\" IsThumbToolTipEnabled=\"False\" VerticalAlignment=\"Center\" Value=\"" + Num(value) + L"\"/></Grid>";
        }

        // A share (0..1) as a slider of percents.
        std::wstring Percent(const std::wstring& name, double share, double def, double mn = 0, double mx = 100, double step = 5, bool enabled = true)
        {
            return NumSlider(name, std::round(share * 100.0), mn, mx, step, L"%", std::round(def * 100.0), enabled);
        }

        // A setting's default ("defaults" in the data, from the core).
        double Def(const wchar_t* group, const wchar_t* key, double fallback)
        {
            return g.data.GetNamedObject(L"defaults", JsonObject()).GetNamedObject(group, JsonObject()).GetNamedNumber(key, fallback);
        }

        // The three style cards (color, transparency, blur) for the default style or one box;
        // `def` is the style the sliders' reset goes to.
        std::wstring StyleCards(const std::wstring& prefix, JsonObject const& st, JsonObject const& def)
        {
            return Card(L"&#xE790;", Str(L"color"), L"", ColorBox(prefix + L"Color", st.GetNamedString(L"color", L"").c_str())) +
                   Card(L"&#xE81E;", Str(L"transparency"), L"", Percent(prefix + L"Opacity", 1.0 - st.GetNamedNumber(L"opacity", 0.6), 1.0 - def.GetNamedNumber(L"opacity", 0.6))) +
                   Card(L"&#xE8B9;", Str(L"blur"), L"", NumSlider(prefix + L"Blur", st.GetNamedNumber(L"blur", 60), 0, 80, 5, L"px", def.GetNamedNumber(L"blur", 60)));
        }

        // A font: the default, then a few of Windows' own, each shown in itself.
        std::wstring FontBox(const std::wstring& name, const std::wstring& font)
        {
            std::wstring x = Opt(L"", Str(L"fontDefault"), font.empty());
            for (const wchar_t* n : { L"Segoe UI Variable Display", L"Bahnschrift", L"Georgia", L"Sitka Text", L"Consolas", L"Segoe Print", L"Ink Free", L"Comic Sans MS" })
                x += L"<ComboBoxItem Tag=\"" + std::wstring(n) + L"\"" + Sel(font == n) + L" AutomationProperties.Name=\"" + n + L"\"><TextBlock Text=\"" + n + L"\" FontFamily=\"" + n + L"\"/></ComboBoxItem>";
            return ComboOf(name, x);
        }

        // A heading inside a group.
        const std::wstring kHeadEnd = L" AutomationProperties.HeadingLevel=\"Level3\"/></Border>";
        std::wstring WHead(const std::wstring& title, bool first = false)
        {
            return L"<Border BorderBrush=\"{ThemeResource CardStrokeColorDefaultBrush}\"" + std::wstring(first ? L"" : L" BorderThickness=\"0,1,0,0\"") +
                   L"><TextBlock Text=\"" + title + L"\" Style=\"{StaticResource DbxSubheadTextStyle}\"" + kHeadEnd;
        }

        // A note inside a group, in line with its heading.
        std::wstring WNote(const std::wstring& text)
        {
            return L"<Border Padding=\"18,0,16,8\"><TextBlock Text=\"" + text + L"\" Style=\"{StaticResource DbxNoteTextStyle}\"/></Border>";
        }

        // An expandable group: its header is as tall as a card, and the cards in `body` become
        // flat rows with a line above each (not under a heading, nor at the top).
        std::wstring Group(const std::wstring& name, const std::wstring& glyph, const std::wstring& title, bool open, std::wstring body, const std::wstring& sub = L"", const std::wstring& subName = L"")
        {
            std::wstring x = L"<Expander x:Name=\"" + name + L"\" HorizontalAlignment=\"Stretch\" HorizontalContentAlignment=\"Stretch\" Padding=\"0\" AutomationProperties.Name=\"" + title + L"\"" + (open ? L" IsExpanded=\"True\"" : L"") + L">"
                             L"<Expander.Header><Grid ColumnSpacing=\"16\" MinHeight=\"66\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                             L"<FontIcon Glyph=\"" + glyph + L"\" FontSize=\"20\" Margin=\"2,0,4,0\" VerticalAlignment=\"Center\"/><StackPanel Grid.Column=\"1\" VerticalAlignment=\"Center\"><TextBlock Text=\"" + title + L"\" TextTrimming=\"CharacterEllipsis\"/>";
            if (!subName.empty())
                x += L"<TextBlock x:Name=\"" + subName + L"\" Text=\"" + sub + L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" TextTrimming=\"CharacterEllipsis\" TextWrapping=\"NoWrap\"/>";
            const std::wstring card = L"<Border Style=\"{StaticResource DbxCardStyle}\"", row = L"<Border Style=\"{StaticResource DbxRowStyle}\"", noLine = L" BorderThickness=\"0\"";
            for (size_t i = 0; (i = body.find(card, i)) != std::wstring::npos; i += row.size()) body.replace(i, card.size(), row);
            if (body.rfind(row, 0) == 0) body.insert(row.size(), noLine);
            for (size_t i = 0; (i = body.find(kHeadEnd + row, i)) != std::wstring::npos;)
            {
                i += kHeadEnd.size() + row.size();
                body.insert(i, noLine);
            }
            return x + L"</StackPanel></Grid></Expander.Header><StackPanel>" + body + L"</StackPanel></Expander>";
        }

        // Pictures side by side, `perRow` of them where the page is wide; as few as fit at `minW`
        // each where it is not (see Reflow).
        std::wstring TileGrid(std::vector<std::wstring> const& tiles, int perRow, int minW)
        {
            std::wstring x = L"<Grid Tag=\"Tiles|" + std::to_wstring(perRow) + L"|" + std::to_wstring(minW) + L"\" ColumnSpacing=\"8\" RowSpacing=\"8\"><Grid.ColumnDefinitions>";
            for (int i = 0; i < perRow; i++) x += L"<ColumnDefinition Width=\"*\"/>";
            x += L"</Grid.ColumnDefinitions><Grid.RowDefinitions>";
            for (size_t i = 0; i < (tiles.size() + perRow - 1) / perRow; i++) x += L"<RowDefinition Height=\"Auto\"/>";
            x += L"</Grid.RowDefinitions>";
            for (size_t i = 0; i < tiles.size(); i++)
                x += L"<Grid Grid.Column=\"" + std::to_wstring(i % perRow) + L"\" Grid.Row=\"" + std::to_wstring(i / perRow) + L"\">" + tiles[i] + L"</Grid>";
            return x + L"</Grid>";
        }

        // A switch as Windows Settings shows it: "On"/"Off" on its left, the switch at the card's
        // right edge (a plain ToggleSwitch is 154 wide with its text on the right, so the switch
        // sits left of the other controls).
        std::wstring Toggle(const std::wstring& name, bool on)
        {
            return L"<StackPanel Orientation=\"Horizontal\" Spacing=\"12\" HorizontalAlignment=\"Right\">"
                   L"<TextBlock x:Name=\"" + name + L"State\" Text=\"" + Str(on ? L"toggleOn" : L"toggleOff") + L"\" VerticalAlignment=\"Center\" AutomationProperties.AccessibilityView=\"Raw\"/>"
                   L"<ToggleSwitch x:Name=\"" + name + L"\" OnContent=\"\" OffContent=\"\" MinWidth=\"0\" Width=\"40\" Margin=\"0\"" +
                   (on ? L" IsOn=\"True\"" : L"") + L"/></StackPanel>";
        }

        // Cards of the same setting for each box: `control` makes one box's.
        std::wstring EachBox(const wchar_t* head, std::function<std::wstring(JsonObject const&, std::wstring const& id)> const& control)
        {
            std::wstring x = Section(Str(head));
            auto boxes = g.data.GetNamedArray(L"boxes", JsonArray());
            if (boxes.Size() == 0) x += L"<TextBlock Text=\"" + Str(L"noBoxes") + L"\" Style=\"{StaticResource DbxNoteTextStyle}\" Margin=\"1,0,0,8\"/>";
            for (auto const& b : boxes)
            {
                auto o = b.GetObject();
                x += Card(L"&#xE8A9;", Esc(std::wstring(o.GetNamedString(L"title", L"").c_str())), L"", control(o, std::to_wstring((long long)o.GetNamedNumber(L"id"))));
            }
            return x;
        }

        std::wstring VersionLine()
        {
            return Caption(L"Deskboxes " + Esc(std::wstring(g.data.GetNamedObject(L"app", JsonObject()).GetNamedString(L"version", L"").c_str())), L"1,12,0,0");
        }

        std::wstring Note(const std::wstring& text)
        {
            return L"<TextBlock Text=\"" + text + L"\" Style=\"{StaticResource DbxNoteTextStyle}\" Margin=\"1,0,0,8\"/>";
        }

        std::wstring IconButton(const std::wstring& name, const wchar_t* glyph, const std::wstring& tip, bool enabled)
        {
            return L"<Button x:Name=\"" + name + L"\" Style=\"{StaticResource DbxIconButtonStyle}\" ToolTipService.ToolTip=\"" + tip + L"\" AutomationProperties.Name=\"" + tip + L"\"" +
                   (enabled ? L"" : L" IsEnabled=\"False\"") + L"><FontIcon Glyph=\"" + glyph + L"\" FontSize=\"14\"/></Button>";
        }

        // Tabs icons can be sorted into (Tag = tab id).
        std::wstring TargetBox(const std::wstring& name, double current, const std::wstring& none)
        {
            std::wstring x;
            if (!none.empty()) x += Opt(L"0", none, current == 0);
            for (auto const& t : g.data.GetNamedArray(L"targets", JsonArray()))
            {
                auto o = t.GetObject();
                double id = o.GetNamedNumber(L"id");
                x += Opt(std::to_wstring((long long)id), Esc(std::wstring(o.GetNamedString(L"name").c_str())), id == current);
            }
            return ComboOf(name, x);
        }

        // One rule: If <kind> <condition> / put into <tab>, its switch, up, down and delete.
        std::wstring RuleCard(JsonObject const& r, uint32_t idx, uint32_t n)
        {
            std::wstring p = L"R" + std::to_wstring((long long)r.GetNamedNumber(L"id"));
            std::wstring kind = r.GetNamedString(L"kind", L"type").c_str();
            std::wstring op = r.GetNamedString(L"op", L"").c_str();
            std::wstring val = Esc(std::wstring(r.GetNamedString(L"value", L"").c_str()));
            std::wstring name = Str(L"ruleIf"), then = Str(L"ruleThen");
            auto list = [&](const wchar_t* part, int width, const std::wstring& items)
            {
                return L"<ComboBox x:Name=\"" + p + part + L"\" AutomationProperties.Name=\"" + name + L"\" HorizontalAlignment=\"Stretch\"" + (width ? L" MinWidth=\"" + std::to_wstring(width) + L"\"" : std::wstring()) + L">" + items + L"</ComboBox>";
            };
            auto text = [&](const std::wstring& hint, const std::wstring& tip)
            {
                return L"<TextBox x:Name=\"" + p + L"Val\" AutomationProperties.Name=\"" + name + L"\" PlaceholderText=\"" + hint + L"\"" + (tip.empty() ? std::wstring() : L" ToolTipService.ToolTip=\"" + tip + L"\"") + L" Text=\"" + val + L"\"/>";
            };
            auto number = [&](const std::wstring& unit)
            {
                return L"<Grid ColumnSpacing=\"8\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\" MinWidth=\"64\" MaxWidth=\"120\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions><NumberBox x:Name=\"" + p + L"Val\" AutomationProperties.Name=\"" + name + L", " + unit +
                       L"\" Minimum=\"0\" SmallChange=\"1\" SpinButtonPlacementMode=\"Compact\" Value=\"" + Num(_wtof(val.c_str())) + L"\"/><TextBlock Grid.Column=\"1\" Text=\"" + unit + L"\" VerticalAlignment=\"Center\"/></Grid>";
            };
            std::vector<std::wstring> parts{ list(L"Kind", 150, Opt(L"type", Str(L"kindType"), kind == L"type") + Opt(L"name", Str(L"kindName"), kind == L"name") +
                 Opt(L"link", Str(L"kindLink"), kind == L"link") + Opt(L"ext", Str(L"kindExt"), kind == L"ext") + Opt(L"age", Str(L"kindAge"), kind == L"age") + Opt(L"size", Str(L"kindSize"), kind == L"size")) };
            if (kind == L"name" || kind == L"link")
            {
                bool link = kind == L"link";
                parts.push_back(list(L"Op", 130, Opt(L"contains", Str(L"opContains"), op == L"contains") + Opt(L"starts", Str(L"opStarts"), op == L"starts") + Opt(L"ends", Str(L"opEnds"), op == L"ends") + Opt(L"is", Str(L"opIs"), op == L"is")));
                // (A shortcut target is hard to guess: the hover note shows what one looks like.)
                parts.push_back(text(Str(link ? L"linkHint" : L"textHint"), link ? Str(L"linkNote") : std::wstring()));
            }
            else if (kind == L"ext")
                parts.push_back(text(Str(L"extHint"), L""));
            else if (kind == L"age")
            {
                parts.push_back(list(L"Op", 130, Opt(L"newer", Str(L"opNewer"), op != L"older") + Opt(L"older", Str(L"opOlder"), op == L"older")));
                parts.push_back(number(Str(op == L"older" ? L"days" : L"daysNewer")));
            }
            else if (kind == L"size")
            {
                parts.push_back(list(L"Op", 130, Opt(L"larger", Str(L"opLarger"), op != L"smaller") + Opt(L"smaller", Str(L"opSmaller"), op == L"smaller")));
                parts.push_back(number(Str(L"mb")));
            }
            else
            {
                std::wstring items;
                for (auto const& c : g.data.GetNamedArray(L"categories", JsonArray()))
                {
                    auto o = c.GetObject();
                    std::wstring id = o.GetNamedString(L"id").c_str();
                    items += Opt(id, Esc(std::wstring(o.GetNamedString(L"name").c_str())), id == op);
                }
                parts.push_back(list(L"Op", 0, items));
            }
            // (As wide as the others where there is room, see the column.)
            std::wstring target = NameControls(TargetBox(p + L"Target", r.GetNamedNumber(L"target", 0), L""), then, L"");
            target.replace(target.find(L" Width=\""), target.find(L">") - target.find(L" Width=\""), L" HorizontalAlignment=\"Stretch\"");
            std::wstring cols, rows, cells;
            for (size_t i = 0; i < parts.size(); i++)
            {
                cols += i + 1 < parts.size() ? L"<ColumnDefinition Width=\"Auto\"/>" : L"<ColumnDefinition Width=\"*\"/>";
                rows += L"<RowDefinition Height=\"Auto\"/>";
                cells += L"<Grid Grid.Column=\"" + std::to_wstring(i) + L"\">" + parts[i] + L"</Grid>";
            }
            std::wstring x = L"<Border Style=\"{StaticResource DbxCardStyle}\"><Grid Tag=\"CardW\" ColumnSpacing=\"16\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                             L"<Grid.RowDefinitions><RowDefinition Height=\"*\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>"
                             L"<Grid Grid.Column=\"1\" ColumnSpacing=\"12\" RowSpacing=\"8\" VerticalAlignment=\"Center\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                             L"<Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>"
                             L"<TextBlock Text=\"" + name + L"\" Margin=\"0,6,0,0\"/><Grid Grid.Column=\"1\" Tag=\"Flow\" ColumnSpacing=\"8\"><Grid.ColumnDefinitions>" + cols + L"</Grid.ColumnDefinitions><Grid.RowDefinitions>" + rows + L"</Grid.RowDefinitions>" + cells +
                             L"</Grid><TextBlock Grid.Row=\"1\" Text=\"" + then + L"\" VerticalAlignment=\"Center\"/><Grid Grid.Row=\"1\" Grid.Column=\"1\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\" MaxWidth=\"" + std::to_wstring(kCtlW) + L"\"/></Grid.ColumnDefinitions>" + target + L"</Grid></Grid>";
            x += L"<StackPanel Grid.Column=\"2\" Orientation=\"Horizontal\" HorizontalAlignment=\"Right\" VerticalAlignment=\"Center\"><ToggleSwitch x:Name=\"" + p + L"On\" AutomationProperties.Name=\"" + Str(L"ruleOn") + L"\" ToolTipService.ToolTip=\"" + Str(L"ruleOn") +
                 L"\" OnContent=\"\" OffContent=\"\" MinWidth=\"0\" Width=\"40\" Margin=\"0,0,12,0\" VerticalAlignment=\"Center\"" + (r.GetNamedBoolean(L"enabled", true) ? L" IsOn=\"True\"" : L"") + L"/>" + IconButton(p + L"Up", L"&#xE70E;", Str(L"moveUp"), idx > 0) +
                 IconButton(p + L"Down", L"&#xE70D;", Str(L"moveDown"), idx + 1 < n) + IconButton(p + L"Del", L"&#xE74D;", Str(L"deleteRule"), true) + L"</StackPanel>";
            return x + L"</Grid></Border>";
        }

        std::wstring PageGeneral()
        {
            auto app = g.data.GetNamedObject(L"app", JsonObject());
            std::wstring lang = app.GetNamedString(L"language", L"").c_str();
            std::wstring x;
            x += Card(L"&#xF2B7;", Str(L"language"), Str(L"languageDesc"),
                      Combo(L"Language", lang, { { L"", Str(L"langAuto") }, { L"en", L"English" }, { L"pl", L"Polski" } }));
            // Explorer's classic menus: with Nilesoft Shell installed, that is Shell's menu.
            {
                bool ns = app.GetNamedBoolean(L"nilesoftInstalled", false);
                x += Card(L"&#xE8FD;", Str(ns ? L"nilesoft" : L"classicMenus"), Str(ns ? L"nilesoftDesc" : L"classicMenusDesc"), Toggle(L"ExplorerMenus", app.GetNamedBoolean(L"explorerMenus", false)));
            }
            x += Card(L"&#xE823;", Str(L"autostart"), Str(L"autostartDesc"), Toggle(L"Autostart", app.GetNamedBoolean(L"autostart", false)));
            x += Card(L"&#xE7E8;", Str(L"disable"), Str(L"disableDesc"), Btn(L"Disable", Str(L"disableButton")));
            return x;
        }

        std::wstring Fill(std::wstring s, const wchar_t* k, const std::wstring& v)
        {
            auto i = s.find(k);
            if (i != std::wstring::npos) s.replace(i, wcslen(k), v);
            return s;
        }

        // "today, 14:02", "yesterday, 9:15", or the date in the user's format and the time.
        std::wstring WhenText(double unix)
        {
            ULONGLONG t = (ULONGLONG)unix * 10000000ULL + 116444736000000000ULL;
            FILETIME ft{ (DWORD)t, (DWORD)(t >> 32) }, lft{};
            SYSTEMTIME st{}, now{};
            FileTimeToLocalFileTime(&ft, &lft);
            FileTimeToSystemTime(&lft, &st);
            GetLocalTime(&now);
            wchar_t tm[64] = {}, dt[128] = {};
            GetTimeFormatEx(LOCALE_NAME_USER_DEFAULT, TIME_NOSECONDS, &st, nullptr, tm, 64);
            // Days apart, by calendar date.
            auto day = [](SYSTEMTIME s)
            {
                s.wHour = s.wMinute = s.wSecond = s.wMilliseconds = 0;
                FILETIME f{};
                SystemTimeToFileTime(&s, &f);
                return (((ULONGLONG)f.dwHighDateTime << 32) | f.dwLowDateTime) / 864000000000ULL;
            };
            ULONGLONG a = day(st), b = day(now);
            if (a == b) return Str(L"updToday") + L", " + tm;
            if (a + 1 == b) return Str(L"updYesterday") + L", " + tm;
            GetDateFormatEx(LOCALE_NAME_USER_DEFAULT, DATE_SHORTDATE, &st, nullptr, dt, 128, nullptr);
            return std::wstring(dt) + L", " + tm;
        }

        // "2026-11-19" in the user's long date format.
        std::wstring LongDate(const std::wstring& iso)
        {
            SYSTEMTIME st{};
            if (iso.size() < 10 || swscanf_s(iso.c_str(), L"%hu-%hu-%hu", &st.wYear, &st.wMonth, &st.wDay) != 3) return L"";
            wchar_t dt[128] = {};
            if (!GetDateFormatEx(LOCALE_NAME_USER_DEFAULT, DATE_LONGDATE, &st, nullptr, dt, 128, nullptr)) return iso.substr(0, 10);
            return dt;
        }

        // Release notes (Markdown as written on GitHub) as text blocks: headings, bullets and
        // paragraphs; emphasis marks and link targets are left out.
        std::wstring NotesXaml(const std::wstring& md)
        {
            auto inl = [](const std::wstring& t)
            {
                std::wstring o;
                for (size_t i = 0; i < t.size(); i++)
                {
                    wchar_t c = t[i];
                    if (c == L'*' || c == L'`') continue;
                    if (c == L'_' && i + 1 < t.size() && t[i + 1] == L'_') { i++; continue; }
                    if (c == L'[')
                    {
                        size_t close = t.find(L"](", i);
                        size_t end = close == std::wstring::npos ? close : t.find(L')', close);
                        if (end != std::wstring::npos) { o += t.substr(i + 1, close - i - 1); i = end; continue; }
                    }
                    o += c;
                }
                return Esc(o);
            };
            std::wstring x, para;
            auto flush = [&]
            {
                if (!para.empty())
                    x += L"<TextBlock Text=\"" + inl(para) + L"\" TextWrapping=\"Wrap\" IsTextSelectionEnabled=\"True\"/>";
                para.clear();
            };
            size_t at = 0;
            int lines = 0;
            while (at <= md.size() && lines < 150)
            {
                size_t e = md.find(L'\n', at);
                if (e == std::wstring::npos) e = md.size();
                std::wstring ln = md.substr(at, e - at);
                at = e + 1;
                lines++;
                while (!ln.empty() && (ln.back() == L'\r' || ln.back() == L' ')) ln.pop_back();
                size_t lead = ln.find_first_not_of(L' ');
                if (lead == std::wstring::npos) { flush(); continue; }
                std::wstring t = ln.substr(lead);
                // Not for a text page: tables (the installer hashes), HTML, pictures and rules;
                // and the hashes' own heading.
                if (t[0] == L'|' || t[0] == L'<' || t.rfind(L"![", 0) == 0 || t == L"---" || t == L"***" || t == L"___" ||
                    (t[0] == L'#' && t.find(L"Installer hash") != std::wstring::npos))
                {
                    flush();
                    continue;
                }
                if (t[0] == L'#')
                {
                    flush();
                    size_t f = t.find_first_not_of(L"# ");
                    if (f == std::wstring::npos) continue;
                    x += L"<TextBlock Text=\"" + inl(t.substr(f)) + L"\" Style=\"{StaticResource BodyStrongTextBlockStyle}\" TextWrapping=\"Wrap\" Margin=\"0,8,0,0\"/>";
                }
                else if (t.size() > 1 && (t[0] == L'-' || t[0] == L'*' || t[0] == L'+' || t[0] == 0x2022) && t[1] == L' ')
                {
                    flush();
                    x += L"<Grid ColumnSpacing=\"10\" Margin=\"" + std::to_wstring(lead >= 2 ? 22 : 4) + L",0,0,0\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                         L"<TextBlock Text=\"&#x2022;\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/><TextBlock Grid.Column=\"1\" Text=\"" + inl(t.substr(2)) + L"\" TextWrapping=\"Wrap\" IsTextSelectionEnabled=\"True\"/></Grid>";
                }
                else
                    para += (para.empty() ? L"" : L" ") + t;
            }
            flush();
            return x;
        }

        // Updates, as Windows Update shows them: what the updater is doing (with its progress and
        // "Restart now"), what changed in the newest version, and the options.
        std::wstring PageUpdates()
        {
            auto up = g.data.GetNamedObject(L"update", JsonObject());
            auto st = up.GetNamedObject(L"status", JsonObject());
            std::wstring state = st.GetNamedString(L"state", L"").c_str();
            std::wstring latest = Esc(std::wstring(st.GetNamedString(L"latest", L"").c_str()));
            std::wstring version = Esc(std::wstring(up.GetNamedString(L"version", L"").c_str()));
            bool dev = state == L"dev", busy = state == L"checking" || state == L"downloading", ready = state == L"ready";
            std::wstring title = state == L"checking" ? Str(L"updChecking")
                               : state == L"downloading" ? Fill(Str(L"updDownloading"), L"{v}", latest)
                               : ready ? Fill(Str(L"updReady"), L"{v}", latest)
                               : state == L"error" ? Str(L"updError")
                               : dev ? Str(L"updDev")
                               : state == L"uptodate" ? Str(L"updUpToDateTitle")
                               : Str(L"updNever");
            std::wstring more;
            if (ready) more = Str(L"updReadyDesc");
            else if (state == L"uptodate") more = Fill(Str(L"updUpToDate"), L"{v}", version);
            else if (dev) more = Str(L"updDevDesc");
            else if (state == L"error")
            {
                std::wstring k = st.GetNamedString(L"error", L"").c_str();
                more = Str(k == L"net" ? L"updErrNet" : k == L"none" ? L"updErrNone" : k == L"server" ? L"updErrServer" : k == L"file" ? L"updErrFile" : L"updErrOther");
            }
            double checked = st.GetNamedNumber(L"checked", 0);
            std::wstring when = checked > 0 && !dev ? Fill(Str(L"updChecked"), L"{t}", WhenText(checked)) : L"";
            // The picture on the left: a turning ring while busy, otherwise what the state is.
            std::wstring icon;
            if (busy)
                icon = L"<ProgressRing IsActive=\"True\" Width=\"36\" Height=\"36\"/>";
            else
            {
                const wchar_t* glyph = ready ? L"&#xE896;" : state == L"uptodate" ? L"&#xE930;" : state == L"error" ? L"&#xE7BA;" : L"&#xE895;";
                const wchar_t* brush = ready ? L"AccentTextFillColorPrimaryBrush" : state == L"uptodate" ? L"SystemFillColorSuccessBrush" : state == L"error" ? L"SystemFillColorCautionBrush" : L"TextFillColorSecondaryBrush";
                icon = std::wstring(L"<FontIcon Glyph=\"") + glyph + L"\" FontSize=\"36\" Foreground=\"{ThemeResource " + brush + L"}\"/>";
            }
            std::wstring x = LR"(<Border Style="{StaticResource DbxPanelStyle}">
  <Grid Tag="CardW" ColumnSpacing="16"><Grid.ColumnDefinitions><ColumnDefinition Width="Auto"/><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions><Grid.RowDefinitions><RowDefinition Height="*"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>)";
            x += L"<Grid Width=\"48\" Height=\"48\" VerticalAlignment=\"Center\">" + icon + L"</Grid>";
            x += L"<StackPanel Grid.Column=\"1\" VerticalAlignment=\"Center\" Spacing=\"2\"><TextBlock Text=\"" + title + L"\" Style=\"{StaticResource SubtitleTextBlockStyle}\" TextWrapping=\"Wrap\"/>";
            if (!more.empty()) x += L"<TextBlock Text=\"" + more + L"\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" TextWrapping=\"Wrap\"/>";
            if (!when.empty()) x += L"<TextBlock Text=\"" + when + L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/>";
            if (state == L"downloading")
            {
                double pct = std::round(st.GetNamedNumber(L"progress", 0) * 100.0);
                x += L"<Grid ColumnSpacing=\"12\" Margin=\"0,10,0,0\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                     L"<ProgressBar x:Name=\"UpdBar\" Maximum=\"100\" Value=\"" + Num(pct) + L"\" VerticalAlignment=\"Center\"" + (pct <= 0 ? L" IsIndeterminate=\"True\"" : L"") + L"/>"
                     L"<TextBlock x:Name=\"UpdPct\" Grid.Column=\"1\" Text=\"" + Num(pct) + L"%\" Style=\"{StaticResource CaptionTextBlockStyle}\" MinWidth=\"32\" TextAlignment=\"Right\"/></Grid>";
            }
            x += L"</StackPanel><StackPanel Grid.Column=\"2\" Orientation=\"Horizontal\" Spacing=\"8\" HorizontalAlignment=\"Right\" VerticalAlignment=\"Center\">";
            if (ready) x += Btn(L"UpdateInstall", Str(L"updRestart"), true, true);
            else x += Btn(L"UpdateNow", Str(L"updNow"), !dev && !busy);
            x += L"</StackPanel></Grid></Border>";

            // What's new.
            std::wstring notes = st.GetNamedString(L"notes", L"").c_str();
            std::wstring nv = Esc(std::wstring(st.GetNamedString(L"notes_version", L"").c_str()));
            std::wstring date = LongDate(st.GetNamedString(L"notes_date", L"").c_str());
            std::wstring head = Str(L"updWhatsNew");
            x += Section(nv.empty() ? Str(L"updWhatsNewHead") : Fill(head, L"{v}", nv));
            x += LR"(<Border Style="{StaticResource DbxPanelStyle}"><StackPanel Spacing="6">)";
            if (!date.empty()) x += L"<TextBlock Text=\"" + Esc(date) + L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/>";
            std::wstring body = NotesXaml(notes);
            x += body.empty() ? L"<TextBlock Text=\"" + Str(L"updNoNotes") + L"\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" TextWrapping=\"Wrap\"/>" : body;
            x += L"</StackPanel></Border>";

            // Options.
            x += Section(Str(L"updOptions"));
            x += Card(L"&#xE895;", Str(L"updAuto"), Str(L"updAutoDesc"), Toggle(L"UpdateAuto", up.GetNamedBoolean(L"auto", true)));
            x += Card(L"&#xE7C1;", Str(L"updBeta"), Str(L"updBetaDesc"), Toggle(L"UpdateBeta", up.GetNamedBoolean(L"beta", false)));
            x += Card(L"&#xE946;", Str(L"updInstalled"), L"Deskboxes " + version,
                      L"<HyperlinkButton Content=\"" + Str(L"updAllReleases") + L"\" NavigateUri=\"https://github.com/deskboxes/deskboxes/releases\"/>");
            return x;
        }

        std::wstring PageBoxes()
        {
            std::wstring x;
            auto boxes = g.data.GetNamedArray(L"boxes", JsonArray());
            if (boxes.Size() == 0) x += Note(Str(L"noBoxes"));
            for (auto const& b : boxes)
            {
                auto o = b.GetObject();
                long long id = (long long)o.GetNamedNumber(L"id");
                std::wstring p = L"Box" + std::to_wstring(id);
                std::wstring title = Esc(std::wstring(o.GetNamedString(L"title", L"").c_str()));
                std::wstring rows = Card(L"&#xE8AC;", Str(L"boxTitle"), L"", TextField(p + L"Title", title));
                rows += StyleCards(p, o.GetNamedObject(L"style", JsonObject()), g.data.GetNamedObject(L"default", JsonObject()));
                rows += Card(L"&#xE74D;", Str(L"remove"), Str(o.GetNamedBoolean(L"folder", false) ? L"removeDescFolder" : L"removeDesc"), Btn(p + L"Remove", Str(L"removeButton")));
                x += Group(p + L"Exp", L"&#xE8A9;", title, g.expanded.count(id) > 0, rows);
            }
            return x;
        }

        // ------------------------------------------------------------ widgets

        // The kinds, as the desktop's menu names them (and with its glyphs).
        struct WKind { const wchar_t* kind; const wchar_t* glyph; const wchar_t* name; const wchar_t* desc; };
        const WKind kWKinds[] = {
            { L"clock", L"&#xE823;", L"wClock", L"wClockDesc" },
            { L"calendar", L"&#xE787;", L"wCalendar", L"wCalendarDesc" },
            { L"weather", L"&#xE706;", L"wWeather", L"wWeatherDesc" },
            { L"photos", L"&#xEB9F;", L"wPhotos", L"wPhotosDesc" },
            { L"stocks", L"&#xE9D2;", L"wStocks", L"wStocksDesc" },
            { L"notes", L"&#xE70B;", L"wNotes", L"wNotesDesc" },
            { L"todo", L"&#xE73A;", L"wTodo", L"wTodoDesc" },
            { L"system", L"&#xE9D9;", L"wSystem", L"wSystemDesc" },
            { L"media", L"&#xE8D6;", L"wMedia", L"wMediaDesc" },
        };

        const WKind& WKindOf(const std::wstring& kind)
        {
            for (auto const& k : kWKinds)
                if (kind == k.kind) return k;
            return kWKinds[0];
        }

        // Today's short weekday ("FRI") and day of the month, for the previews.
        std::pair<std::wstring, std::wstring> TodayShort()
        {
            SYSTEMTIME st{};
            GetLocalTime(&st);
            wchar_t wd[32] = {};
            GetDateFormatEx(LOCALE_NAME_USER_DEFAULT, 0, &st, L"ddd", wd, 32, nullptr);
            CharUpperBuffW(wd, (DWORD)wcslen(wd));
            return { Esc(wd), std::to_wstring(st.wDay) };
        }

        // A kind's picture on the add button: the widget, small, on a wallpaper.
        std::wstring WPreview(const std::wstring& kind)
        {
            const std::wstring glass = L"Background=\"#B8202020\" BorderBrush=\"#30FFFFFF\" BorderThickness=\"1\" CornerRadius=\"7\"";
            auto bar = [](int w, const wchar_t* fill)
            {
                return L"<Rectangle Width=\"" + std::to_wstring(w) + L"\" Height=\"5\" RadiusX=\"2.5\" RadiusY=\"2.5\" Fill=\"" + fill + L"\" HorizontalAlignment=\"Left\"/>";
            };
            auto [wd, day] = TodayShort();
            std::wstring m;
            if (kind == L"clock")
                m = L"<StackPanel><TextBlock Text=\"10:09\" FontFamily=\"Segoe UI Variable Display\" FontSize=\"40\" FontWeight=\"SemiBold\" Foreground=\"White\" HorizontalAlignment=\"Center\"/>"
                    L"<TextBlock Text=\"" + wd + L" " + day + L"\" FontSize=\"11\" FontWeight=\"SemiBold\" Foreground=\"#E6FFFFFF\" HorizontalAlignment=\"Center\" Margin=\"0,-6,0,0\"/></StackPanel>";
            else if (kind == L"calendar")
                m = L"<Border Width=\"124\" Height=\"72\" " + glass + L"><Grid ColumnSpacing=\"10\" Padding=\"10,0\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                    L"<StackPanel VerticalAlignment=\"Center\"><TextBlock Text=\"" + wd + L"\" FontSize=\"10\" FontWeight=\"SemiBold\" Foreground=\"#FFFF6B6B\" HorizontalAlignment=\"Center\"/>"
                    L"<TextBlock Text=\"" + day + L"\" FontFamily=\"Segoe UI Variable Display\" FontSize=\"28\" FontWeight=\"SemiBold\" Foreground=\"White\" HorizontalAlignment=\"Center\" Margin=\"0,-4,0,0\"/></StackPanel>"
                    L"<StackPanel Grid.Column=\"1\" VerticalAlignment=\"Center\" Spacing=\"7\">"
                    L"<StackPanel Orientation=\"Horizontal\" Spacing=\"5\"><Ellipse Width=\"5\" Height=\"5\" Fill=\"#FF60CDFF\" VerticalAlignment=\"Center\"/>" + bar(36, L"#B3FFFFFF") + L"</StackPanel>"
                    L"<StackPanel Orientation=\"Horizontal\" Spacing=\"5\"><Ellipse Width=\"5\" Height=\"5\" Fill=\"#FFFF6B6B\" VerticalAlignment=\"Center\"/>" + bar(28, L"#80FFFFFF") + L"</StackPanel>"
                    L"<StackPanel Orientation=\"Horizontal\" Spacing=\"5\"><Ellipse Width=\"5\" Height=\"5\" Fill=\"#FF60CDFF\" VerticalAlignment=\"Center\"/>" + bar(32, L"#80FFFFFF") + L"</StackPanel>"
                    L"</StackPanel></Grid></Border>";
            else if (kind == L"weather")
                m = L"<Border Width=\"124\" Height=\"72\" " + glass + L"><Grid ColumnSpacing=\"8\" Padding=\"12,0\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                    L"<FontIcon Glyph=\"&#xE706;\" FontSize=\"30\" Foreground=\"#FFFFC83D\" VerticalAlignment=\"Center\"/>"
                    L"<StackPanel Grid.Column=\"1\" VerticalAlignment=\"Center\" Spacing=\"3\"><TextBlock Text=\"21&#x00B0;\" FontFamily=\"Segoe UI Variable Display\" FontSize=\"28\" FontWeight=\"SemiBold\" Foreground=\"White\"/>" +
                    bar(40, L"#99FFFFFF") + L"</StackPanel></Grid></Border>";
            else if (kind == L"photos")
                m = L"<Grid Width=\"124\" Height=\"76\" CornerRadius=\"7\" BorderBrush=\"#40FFFFFF\" BorderThickness=\"1\"><Grid.Background><LinearGradientBrush StartPoint=\"0,0\" EndPoint=\"0,1\">"
                    L"<GradientStop Color=\"#FF6FA8DC\" Offset=\"0\"/><GradientStop Color=\"#FFF6D7A7\" Offset=\"0.85\"/></LinearGradientBrush></Grid.Background>"
                    L"<Ellipse Width=\"16\" Height=\"16\" Fill=\"#FFFFF3D1\" HorizontalAlignment=\"Right\" VerticalAlignment=\"Top\" Margin=\"0,12,22,0\"/>"
                    L"<Polygon Points=\"0,76 0,52 26,34 48,50 72,28 102,48 124,40 124,76\" Fill=\"#FF3F6B57\"/>"
                    L"<Polygon Points=\"0,76 0,62 34,52 66,64 98,54 124,60 124,76\" Fill=\"#FF2C4B3E\"/></Grid>";
            else if (kind == L"notes")
                m = L"<Border Width=\"124\" Height=\"72\" " + glass + L" Padding=\"12,12\"><StackPanel Spacing=\"8\">" + bar(92, L"#E6FFFFFF") + bar(100, L"#99FFFFFF") + bar(64, L"#99FFFFFF") +
                    L"</StackPanel></Border>";
            else if (kind == L"todo")
            {
                auto row = [&](bool done, int w)
                {
                    std::wstring c = done ? L"<Grid Width=\"10\" Height=\"10\"><Ellipse Fill=\"#FF60CDFF\"/><FontIcon Glyph=\"&#xE73E;\" FontSize=\"7\" Foreground=\"#FF101010\"/></Grid>"
                                          : L"<Ellipse Width=\"10\" Height=\"10\" Stroke=\"#B3FFFFFF\" StrokeThickness=\"1.2\"/>";
                    return L"<StackPanel Orientation=\"Horizontal\" Spacing=\"7\">" + c + L"<Grid VerticalAlignment=\"Center\">" + bar(w, done ? L"#59FFFFFF" : L"#B3FFFFFF") + L"</Grid></StackPanel>";
                };
                m = L"<Border Width=\"124\" Height=\"72\" " + glass + L" Padding=\"12,10\"><StackPanel Spacing=\"7\">" + row(true, 60) + row(false, 76) + row(false, 50) + L"</StackPanel></Border>";
            }
            else if (kind == L"system")
                m = L"<Border Width=\"124\" Height=\"72\" " + glass + L" Padding=\"10,8\"><Grid ColumnSpacing=\"10\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                    L"<StackPanel><TextBlock Text=\"23%\" FontFamily=\"Segoe UI Variable Display\" FontSize=\"16\" FontWeight=\"SemiBold\" Foreground=\"White\"/>"
                    L"<Polyline Points=\"0,24 8,20 16,22 24,12 32,16 40,8 48,14\" Stroke=\"#FF60CDFF\" StrokeThickness=\"1.6\" StrokeLineJoin=\"Round\" Margin=\"0,4,0,0\"/></StackPanel>"
                    L"<StackPanel Grid.Column=\"1\" VerticalAlignment=\"Center\" Spacing=\"9\">"
                    L"<Grid><Rectangle Height=\"5\" RadiusX=\"2.5\" RadiusY=\"2.5\" Fill=\"#30FFFFFF\"/>" + bar(30, L"#FFC69CFF") + L"</Grid>"
                    L"<Grid><Rectangle Height=\"5\" RadiusX=\"2.5\" RadiusY=\"2.5\" Fill=\"#30FFFFFF\"/>" + bar(20, L"#FF5ED6CC") + L"</Grid>"
                    L"<Grid><Rectangle Height=\"5\" RadiusX=\"2.5\" RadiusY=\"2.5\" Fill=\"#30FFFFFF\"/>" + bar(12, L"#FF60CDFF") + L"</Grid>"
                    L"</StackPanel></Grid></Border>";
            else if (kind == L"media")
                m = L"<Border Width=\"124\" Height=\"72\" " + glass + L" Padding=\"9\"><Grid ColumnSpacing=\"9\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                    L"<Border Width=\"52\" Height=\"52\" CornerRadius=\"5\" VerticalAlignment=\"Center\"><Border.Background><LinearGradientBrush StartPoint=\"0,0\" EndPoint=\"1,1\"><GradientStop Color=\"#FFFF7A9A\" Offset=\"0\"/><GradientStop Color=\"#FF7A5CFF\" Offset=\"1\"/></LinearGradientBrush></Border.Background>"
                    L"<FontIcon Glyph=\"&#xE8D6;\" FontSize=\"18\" Foreground=\"#CCFFFFFF\"/></Border>"
                    L"<StackPanel Grid.Column=\"1\" VerticalAlignment=\"Center\" Spacing=\"6\">" + bar(44, L"#E6FFFFFF") + bar(30, L"#80FFFFFF") +
                    L"<StackPanel Orientation=\"Horizontal\" Spacing=\"7\" Margin=\"0,3,0,0\"><FontIcon Glyph=\"&#xE892;\" FontSize=\"8\" Foreground=\"White\"/>"
                    L"<Grid Width=\"16\" Height=\"16\"><Ellipse Fill=\"White\"/><FontIcon Glyph=\"&#xE768;\" FontSize=\"7\" Foreground=\"#FF101010\"/></Grid>"
                    L"<FontIcon Glyph=\"&#xE893;\" FontSize=\"8\" Foreground=\"White\"/></StackPanel></StackPanel></Grid></Border>";
            else
                m = L"<Border Width=\"124\" Height=\"72\" " + glass + L" Padding=\"10,8\"><Grid><Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"*\"/></Grid.RowDefinitions>"
                    L"<TextBlock Text=\"AAPL\" FontSize=\"11\" FontWeight=\"SemiBold\" Foreground=\"White\"/>"
                    L"<TextBlock Text=\"+1.24%\" FontSize=\"11\" FontWeight=\"SemiBold\" Foreground=\"#FF6CCB5F\" HorizontalAlignment=\"Right\"/>"
                    L"<Polyline Grid.Row=\"1\" Points=\"0,30 10,26 20,28 30,20 40,23 50,15 60,18 70,10 80,13 90,6 102,8\" Stroke=\"#FF6CCB5F\" StrokeThickness=\"1.6\" StrokeLineJoin=\"Round\" VerticalAlignment=\"Bottom\" Margin=\"0,0,0,2\"/></Grid></Border>";
            return L"<Grid Height=\"104\" CornerRadius=\"5\"><Grid.Background><LinearGradientBrush StartPoint=\"0,0\" EndPoint=\"1,1\"><GradientStop Color=\"#FF2F4F7F\" Offset=\"0\"/><GradientStop Color=\"#FFB4643A\" Offset=\"1\"/></LinearGradientBrush></Grid.Background>"
                   L"<Viewbox StretchDirection=\"DownOnly\" Margin=\"8\">" + m + L"</Viewbox></Grid>";
        }

        std::wstring WAddButton(const WKind& k)
        {
            std::wstring name = Str(k.name);
            return L"<Button x:Name=\"WAdd_" + std::wstring(k.kind) + L"\" AutomationProperties.Name=\"" + Str(L"wAdd") + L": " + name + L"\" Style=\"{StaticResource DbxTileButtonStyle}\" Padding=\"6,6,6,10\" VerticalContentAlignment=\"Top\">"
                   L"<StackPanel Spacing=\"2\">" + WPreview(k.kind) +
                   L"<TextBlock Style=\"{StaticResource BodyStrongTextBlockStyle}\" TextAlignment=\"Center\" TextWrapping=\"Wrap\" Margin=\"0,8,0,0\"><Run FontFamily=\"{StaticResource SymbolThemeFontFamily}\" FontSize=\"11\" FontWeight=\"Normal\" Text=\"&#xE710;\"/><Run Text=\"&#xA0; " + name + L"\"/></TextBlock>"
                   L"<TextBlock Text=\"" + Str(k.desc) + L"\" Style=\"{StaticResource DbxCaptionTextStyle}\" TextAlignment=\"Center\" MaxLines=\"2\"/>"
                   L"</StackPanel></Button>";
        }

        // "18:00" in the user's own time format.
        std::wstring TimeText(const std::wstring& hm)
        {
            SYSTEMTIME st{};
            if (swscanf_s(hm.c_str(), L"%hu:%hu", &st.wHour, &st.wMinute) != 2 || st.wHour > 23 || st.wMinute > 59) return hm;
            st.wYear = 2000; st.wMonth = 1; st.wDay = 1;
            wchar_t b[64] = {};
            return GetTimeFormatEx(LOCALE_NAME_USER_DEFAULT, TIME_NOSECONDS, &st, nullptr, b, 64) ? b : hm;
        }

        // An event's day: its date, or for a yearly one the month and day.
        std::wstring EventDay(const std::wstring& iso, bool yearly)
        {
            SYSTEMTIME st{};
            if (iso.size() < 10 || swscanf_s(iso.c_str(), L"%hu-%hu-%hu", &st.wYear, &st.wMonth, &st.wDay) != 3) return iso;
            // (DATE_MONTHDAY fails here: the locale's own month-and-day pattern instead.)
            wchar_t pat[80] = {}, b[128] = {};
            bool md = yearly && GetLocaleInfoEx(LOCALE_NAME_USER_DEFAULT, LOCALE_SMONTHDAY, pat, 80) > 0;
            if (!GetDateFormatEx(LOCALE_NAME_USER_DEFAULT, md ? 0 : DATE_LONGDATE, &st, md ? pat : nullptr, b, 128, nullptr)) return iso;
            return b;
        }

        // Where a clock or weather widget is: what it shows now, and a search for another place
        // (a clock's own place can be reset to this PC's time zone).
        std::wstring PlaceCard(const std::wstring& p, const std::wstring& now, bool clock, bool set)
        {
            std::wstring ctl = L"<StackPanel Orientation=\"Horizontal\" Spacing=\"8\">";
            if (clock && set) ctl += IconButton(p + L"PlaceClear", L"&#xE777;", Str(L"wPlaceClearTip"), true);
            ctl += L"<AutoSuggestBox x:Name=\"" + p + L"Place\" PlaceholderText=\"" + Str(L"wPlaceHint") + L"\" QueryIcon=\"Find\" Width=\"" + std::to_wstring(kCtlW) + L"\" VerticalAlignment=\"Center\"/></StackPanel>";
            return Card(L"&#xE909;", Str(clock ? L"wZone" : L"wPlace"), now, ctl, p + L"PlaceNow");
        }

        // The widget sidebar: on, always visible or rolled up (and how it opens), its edge, its screen.
        std::wstring WSidebar(JsonObject const& s)
        {
            bool on = s.GetNamedBoolean(L"on", false), pinned = s.GetNamedBoolean(L"pinned", false);
            std::wstring x = Section(Str(L"wSide"));
            x += Card(L"&#xE8A0;", Str(L"wSideOn"), Str(L"wSideOnDesc"), Toggle(L"SideOn", on));
            if (!on) return x;
            x += Card(L"&#xE718;", Str(L"wSidePinned"), Str(L"wSidePinnedDesc"), Toggle(L"SidePinned", pinned));
            if (!pinned)
                x += Card(L"&#xE8A7;", Str(L"wSideOpen"), Str(L"wSideOpenDesc"),
                          Combo(L"SideOpen", s.GetNamedBoolean(L"click", false) ? L"click" : L"point", { { L"point", Str(L"wSidePoint") }, { L"click", Str(L"wSideClick") } }));
            x += Card(L"&#xE8AB;", Str(L"wSideEdge"), L"",
                      Combo(L"SideEdge", s.GetNamedBoolean(L"left", false) ? L"left" : L"right", { { L"left", Str(L"wSideLeft") }, { L"right", Str(L"wSideRight") } }));
            auto screens = s.GetNamedArray(L"screens", JsonArray());
            if (screens.Size() > 1)
            {
                std::wstring cur = std::to_wstring((long long)s.GetNamedNumber(L"screen", 0));
                std::wstring c;
                for (auto const& v : screens)
                {
                    auto o = v.GetObject();
                    std::wstring id = std::to_wstring((long long)o.GetNamedNumber(L"id", 0));
                    c += Opt(id.c_str(), Esc(std::wstring(o.GetNamedString(L"name", L"").c_str())), id == cur);
                }
                x += Card(L"&#xE7F4;", Str(L"wSideScreen"), L"", ComboOf(L"SideScreen", c));
            }
            return x;
        }

        // One widget's group: what it shows, then how it looks (size, then its background as a
        // box's: color, transparency, blur), then lock and remove.
        std::wstring WidgetGroup(JsonObject const& o)
        {
            long long id = (long long)o.GetNamedNumber(L"id");
            std::wstring p = L"W" + std::to_wstring(id);
            std::wstring kind = o.GetNamedString(L"kind", L"").c_str();
            auto const& k = WKindOf(kind);
            auto opts = o.GetNamedObject(L"opts", JsonObject());
            auto opt = [&](const wchar_t* key) { return std::wstring(opts.GetNamedString(key, L"").c_str()); };
            auto flag = [&](const wchar_t* key, bool def) { return o.GetNamedBoolean(key, def); };
            std::wstring size = o.GetNamedString(L"size", L"m").c_str();
            bool background = o.GetNamedBoolean(L"background", true);
            bool analog = o.GetNamedString(L"face", L"") == L"analog";
            bool locked = o.GetNamedBoolean(L"locked", false);
            std::wstring place = Esc(opt(L"place"));
            std::wstring folder = o.GetNamedString(L"folder", L"").c_str();
            std::wstring symbols = o.GetNamedString(L"symbols", L"").c_str();

            // What it is, under its name: "Medium · Analog · Tokyo".
            std::wstring sum = Str(size == L"s" ? L"wSizeS" : size == L"l" ? L"wSizeL" : L"wSizeM");
            auto also = [&](const std::wstring& s) { if (!s.empty()) sum += L"  \x00B7  " + s; };
            if (kind == L"clock") { also(Str(analog ? L"wAnalog" : L"wDigital")); also(place.empty() ? Str(L"wLocal") : place); }
            else if (kind == L"weather") also(place.empty() ? Str(L"wNoPlace") : place);
            else if (kind == L"photos") also(Esc(folder.substr(folder.find_last_of(L'\\') == std::wstring::npos ? 0 : folder.find_last_of(L'\\') + 1)));
            else if (kind == L"stocks") also(Esc(symbols));
            else if (kind == L"notes")
            {
                std::wstring t = o.GetNamedString(L"notePlain", L"").c_str();
                t = t.substr(0, t.find(L'\n'));
                if (t.size() > 48) t = t.substr(0, 47) + L"\x2026";
                also(Esc(t));
            }
            else if (kind == L"todo") also(Fill(Str(L"wLeft"), L"{n}", std::to_wstring((long long)o.GetNamedNumber(L"left", 0))));
            if (o.GetNamedBoolean(L"inSidebar", false)) also(Str(L"wInSideShort"));
            else if (locked) also(Str(L"wLocked"));

            // What it shows.
            std::wstring x, look;
            if (kind == L"clock")
            {
                x += WHead(Str(L"wHeadTime"), true);
                x += PlaceCard(p, place.empty() ? Str(L"wLocalDesc") : place, true, !place.empty());
                if (!analog)
                    x += Card(L"&#xE823;", Str(L"wH24"), L"", Combo(p + L"H24", opt(L"h24"), { { L"", Str(L"wH24Auto") }, { L"0", Str(L"wH12") }, { L"1", Str(L"wH24On") } }));
                x += Card(L"&#xE916;", Str(analog ? L"wSecondsHand" : L"wSeconds"), L"", Toggle(p + L"Seconds", flag(L"seconds", analog)));
                x += Card(L"&#xE787;", Str(L"wDate"), L"", Toggle(p + L"Date", flag(L"date", true)));
                look += Card(L"&#xE823;", Str(L"wFace"), L"", Combo(p + L"Face", analog ? L"analog" : L"", { { L"", Str(L"wDigital") }, { L"analog", Str(L"wAnalog") } }));
                if (analog)
                {
                    look += Card(L"&#xE8D2;", Str(L"wNumbers"), L"", Toggle(p + L"Numbers", flag(L"numbers", false)));
                    look += Card(L"&#xE7A8;", Str(L"wMarks"), L"", Combo(p + L"Marks", opt(L"marks"), { { L"", Str(L"wMarksAll") }, { L"hours", Str(L"wMarksHours") }, { L"none", Str(L"wMarksNone") } }));
                }
                else
                {
                    look += Card(L"&#xE8DD;", Str(L"wWeight"), L"", Combo(p + L"Weight", opt(L"weight"), { { L"light", Str(L"wWeightLight") }, { L"regular", Str(L"wWeightRegular") }, { L"", Str(L"wWeightSemibold") }, { L"bold", Str(L"wWeightBold") } }));
                    if (size != L"s")
                        look += Card(L"&#xE8E3;", Str(L"wAlign"), L"", Combo(p + L"Align", opt(L"align"), { { L"left", Str(L"wAlignLeft") }, { L"", Str(L"wAlignCenter") }, { L"right", Str(L"wAlignRight") } }));
                }
            }
            else if (kind == L"calendar")
            {
                x += WHead(Str(L"wCalendar"), true);
                x += Card(L"&#xE8FD;", Str(L"wWeeks"), Str(L"wWeeksDesc"), Toggle(p + L"Weeks", flag(L"weeks", false)));
                x += Card(L"&#xE790;", Str(L"wRed"), L"", Toggle(p + L"Red", flag(L"redDays", true)));
            }
            else if (kind == L"weather")
            {
                x += WHead(Str(L"wWeather"), true);
                x += PlaceCard(p, place.empty() ? Str(L"wNoPlace") : place, false, !place.empty());
                std::wstring u = o.GetNamedString(L"units", L"c").c_str();
                x += Card(L"&#xE9CA;", Str(L"wUnits"), L"", Combo(p + L"Units", opt(L"units"), { { L"", Fill(Str(L"wUnitsAuto"), L"{u}", u == L"f" ? L"&#x00B0;F" : L"&#x00B0;C") }, { L"c", Str(L"wUnitsC") }, { L"f", Str(L"wUnitsF") } }));
                if (size == L"m")
                    x += Card(L"&#xE8FD;", Str(L"wDetail"), L"", Combo(p + L"Detail", opt(L"detail"), { { L"", Str(L"wDetailHours") }, { L"daily", Str(L"wDetailDays") } }));
            }
            else if (kind == L"photos")
            {
                x += WHead(Str(L"wPhotos"), true);
                x += Card(L"&#xE8B7;", Str(L"wFolder"), Esc(folder), Btn(p + L"Pick", Str(L"wFolderPick")), p + L"FolderNow");
                int every = _wtoi(opt(L"every").c_str());
                std::wstring ev = std::to_wstring(every <= 0 ? 60 : every);
                x += Card(L"&#xE916;", Str(L"wEvery"), L"", Combo(p + L"Every", ev, { { L"10", Str(L"wEvery10") }, { L"30", Str(L"wEvery30") }, { L"60", Str(L"wEvery60") }, { L"300", Str(L"wEvery300") }, { L"900", Str(L"wEvery900") }, { L"3600", Str(L"wEvery3600") } }));
                x += Card(L"&#xE8AB;", Str(L"wTransition"), L"", Combo(p + L"Transition", opt(L"transition"), { { L"", Str(L"wTrFade") }, { L"slide", Str(L"wTrSlide") }, { L"zoom", Str(L"wTrZoom") }, { L"flip", Str(L"wTrFlip") }, { L"kenburns", Str(L"wTrKen") }, { L"none", Str(L"wTrNone") } }));
                x += Card(L"&#xE8B1;", Str(L"wShuffle"), L"", Toggle(p + L"Shuffle", flag(L"shuffle", true)));
                x += Card(L"&#xE8B7;", Str(L"wSub"), L"", Toggle(p + L"Sub", flag(L"sub", true)));
                look += Card(L"&#xEB9F;", Str(L"wFrame"), L"", Combo(p + L"Frame", opt(L"frame"), { { L"", Str(L"wFrameNone") }, { L"print", Str(L"wFramePrint") }, { L"glass", Str(L"wFrameGlass") } }));
                look += Card(L"&#xE9A6;", Str(L"wFit"), L"", Combo(p + L"Fit", opt(L"fit"), { { L"", Str(L"wFitFill") }, { L"fit", Str(L"wFitFit") } }));
                look += Card(L"&#xE8EC;", Str(L"wCaption"), L"", Toggle(p + L"Caption", flag(L"caption", false)));
            }
            else if (kind == L"stocks")
            {
                x += WHead(Str(L"wStocks"), true);
                x += Card(L"&#xE9D2;", Str(L"wSymbols"), Str(L"wSymbolsDesc"), TextField(p + L"Symbols", Esc(symbols), L"AAPL, MSFT, ^GSPC"));
            }
            else if (kind == L"notes")
            {
                x += WHead(Str(L"wNotes"), true);
                x += WNote(Str(L"wNoteHint"));
                x += Card(L"&#xE8AC;", Str(L"wNoteTitle"), Str(L"wNoteTitleDesc"), TextField(p + L"NoteTitle", Esc(opt(L"title")), Str(L"wNoteTitleHint")));
                x += Card(L"&#xE823;", Str(L"wStamp"), Str(L"wStampDesc"), Toggle(p + L"Stamp", flag(L"stamp", false)));
                look += Card(L"&#xE70B;", Str(L"wNoteStyle"), Str(L"wNoteStyleDesc"), Combo(p + L"NoteStyle", opt(L"notestyle"), { { L"", Str(L"wNotePlain") }, { L"sticky", Str(L"wNoteSticky") }, { L"lined", Str(L"wNoteLined") } }));
                look += Card(L"&#xE790;", Str(L"wPaper"), Str(L"wPaperDesc"), Combo(p + L"Paper", opt(L"paper"), { { L"", Str(L"wPaperYellow") }, { L"orange", Str(L"wPaperOrange") }, { L"pink", Str(L"wPaperPink") }, { L"purple", Str(L"wPaperPurple") }, { L"blue", Str(L"wPaperBlue") }, { L"green", Str(L"wPaperGreen") } }));
                look += Card(L"&#xE8E9;", Str(L"wFSize"), L"", NumSlider(p + L"FSize", o.GetNamedNumber(L"fsize", 14), 10, 28, 1, L"px", o.GetNamedNumber(L"fsizeDef", 14)));
                look += Card(L"&#xE8DD;", Str(L"wWeight"), L"", Combo(p + L"Weight", opt(L"weight"), { { L"light", Str(L"wWeightLight") }, { L"", Str(L"wWeightRegular") }, { L"semibold", Str(L"wWeightSemibold") }, { L"bold", Str(L"wWeightBold") } }));
                look += Card(L"&#xE8E4;", Str(L"wAlign"), L"", Combo(p + L"Align", opt(L"align"), { { L"", Str(L"wAlignLeft") }, { L"center", Str(L"wAlignCenter") }, { L"right", Str(L"wAlignRight") } }));
            }
            else if (kind == L"todo")
            {
                x += WHead(Str(L"wTodo"), true);
                x += Card(L"&#xE8AC;", Str(L"wTodoTitle"), Str(L"wTodoTitleDesc"), TextField(p + L"TodoTitle", Esc(opt(L"title")), Str(L"wTodoTitleHint")));
                x += Card(L"&#xE8EF;", Str(L"wCount"), L"", Toggle(p + L"Count", flag(L"count", true)));
                x += Card(L"&#xE73A;", Str(L"wHideDone"), Str(L"wHideDoneDesc"), Toggle(p + L"HideDone", flag(L"hidedone", false)));
                x += Card(L"&#xE894;", Str(L"wClearDone"), Str(L"wClearDoneDesc"), Btn(p + L"ClearDone", Str(L"wClearDoneButton")));
            }
            else if (kind == L"system")
            {
                x += WHead(Str(L"wSystem"), true);
                x += Card(L"&#xEDA2;", Str(L"wShowDisk"), Str(L"wShowDiskDesc"), Toggle(p + L"Disk", flag(L"disk", true)));
                x += Card(L"&#xE968;", Str(L"wShowNet"), L"", Toggle(p + L"Net", flag(L"net", true)));
                look += Card(L"&#xE950;", Str(L"wCpuColor"), Str(L"wAutoAccent"), PaletteBox(p + L"CpuColor", opt(L"cpucolor")));
                look += Card(L"&#xE964;", Str(L"wMemColor"), L"", PaletteBox(p + L"MemColor", opt(L"memcolor")));
                look += Card(L"&#xEDA2;", Str(L"wDiskColor"), L"", PaletteBox(p + L"DiskColor", opt(L"diskcolor")));
                look += Card(L"&#xE968;", Str(L"wNetColor"), Str(L"wNetColorDesc"), PaletteBox(p + L"NetColor", opt(L"netcolor")));
            }
            else if (kind == L"media")
            {
                x += WHead(Str(L"wMedia"), true);
                x += WNote(Str(L"wMediaHint"));
                x += Card(L"&#xEB9F;", Str(L"wShowArt"), L"", Toggle(p + L"Art", flag(L"art", true)));
                x += Card(L"&#xE916;", Str(L"wShowProgress"), Str(L"wShowProgressDesc"), Toggle(p + L"Progress", flag(L"progress", true)));
                x += Card(L"&#xE71D;", Str(L"wShowApp"), L"", Toggle(p + L"AppName", flag(L"appname", true)));
                look += Card(L"&#xE71A;", Str(L"wArtRadius"), Str(L"wArtRadiusDesc"),
                             NumSlider(p + L"ArtRadius", o.GetNamedNumber(L"artradius", 6), 0, 32, 1, L"px", o.GetNamedNumber(L"artradiusDef", 6)));
            }

            // How it looks: its size, its own options, and (a photo frame's frame is its
            // background) a background as a box has, its color, transparency and blur under it.
            x += WHead(Str(L"wHeadLook"));
            x += Card(L"&#xE740;", Str(L"wSize"), L"", Combo(p + L"Size", size, { { L"s", Str(L"wSizeS") }, { L"m", Str(L"wSizeM") }, { L"l", Str(L"wSizeL") } }));
            x += look;
            // Its text: font, color, accent (what has one: the calendar's today, a hand's seconds).
            if (kind != L"photos")
            {
                x += Card(L"&#xE8D2;", Str(L"wFont"), L"", FontBox(p + L"Font", opt(L"font")));
                x += Card(L"&#xE8D3;", Str(L"wTextColor"), L"", PaletteBox(p + L"Text", opt(L"text")));
                if (kind == L"calendar" || analog || kind == L"todo")
                    x += Card(L"&#xE790;", Str(L"wAccent"), L"", PaletteBox(p + L"Accent", opt(L"accent")));
            }
            if (!analog)
            {
                std::wstring r = opt(L"radius");
                double boxes = g.data.GetNamedObject(L"look", JsonObject()).GetNamedNumber(L"radius", 8);
                x += Card(L"&#xE71A;", Str(L"corners"), L"", NumSlider(p + L"Radius", r.empty() ? boxes : _wtof(r.c_str()), 0, 32, 1, L"px", boxes));
            }
            x += Card(L"&#xE7C4;", Str(L"wShadow"), L"", Toggle(p + L"Shadow", flag(L"shadow", true)));
            if (kind != L"photos")
            {
                x += Card(L"&#xE771;", Str(L"wBg"), L"", Toggle(p + L"Bg", background));
                if (background)
                {
                    if (kind == L"weather")
                    {
                        x += Card(L"&#xE706;", Str(L"wSky"), Str(L"wSkyDesc"), Toggle(p + L"Sky", flag(L"sky", false)));
                        x += Card(L"&#xE945;", Str(L"wEffects"), Str(L"wEffectsDesc"), Toggle(p + L"Effects", flag(L"effects", true)));
                    }
                    x += StyleCards(p, o.GetNamedObject(L"style", JsonObject()), g.data.GetNamedObject(L"default", JsonObject()));
                }
            }
            x += Card(L"&#xE768;", Str(L"wAnim"), Str(L"wAnimDesc"), Toggle(p + L"Anim", flag(L"anim", true)));

            bool side = o.GetNamedBoolean(L"inSidebar", false);
            x += Card(L"&#xE8A0;", Str(L"wInSide"), Str(L"wInSideDesc"), Toggle(p + L"Side", side));
            if (!side) x += Card(L"&#xE72E;", Str(L"wLock"), Str(L"wLockDesc"), Toggle(p + L"Lock", locked));
            x += Card(L"&#xE74D;", Str(L"wRemove"), L"", Btn(p + L"Remove", Str(L"wRemoveButton")));
            return Group(p + L"Exp", k.glyph, Str(k.name), g.wexpanded.count(id) > 0, x, sum, p + L"Sum");
        }

        // Widgets: add one, each one's options, and the calendar's holidays and events.
        std::wstring PageWidgets()
        {
            auto wd = g.data.GetNamedObject(L"widgets", JsonObject());
            auto list = wd.GetNamedArray(L"list", JsonArray());
            std::wstring x = Section(Str(L"wAdd"));
            std::vector<std::wstring> adds;
            for (auto const& k : kWKinds) adds.push_back(WAddButton(k));
            x += TileGrid(adds, 5, 128) + Caption(Str(L"wAddNote"));
            x += WSidebar(wd.GetNamedObject(L"sidebar", JsonObject()));
            x += Section(Str(L"wYours"));
            if (list.Size() == 0) x += Note(Str(L"wNone"));
            bool anyCal = false;
            for (auto const& v : list)
            {
                auto o = v.GetObject();
                anyCal |= o.GetNamedString(L"kind", L"") == L"calendar";
                x += WidgetGroup(o);
            }
            auto cal = wd.GetNamedObject(L"calendar", JsonObject());
            auto events = cal.GetNamedArray(L"events", JsonArray());
            if (!anyCal && events.Size() == 0) return x;
            x += Section(Str(L"wCalHead"));
            std::wstring hol = cal.GetNamedString(L"holidays", L"").c_str(), region = cal.GetNamedString(L"region", L"").c_str();
            std::wstring here = region == L"PL" ? Str(L"wHolPL") : region == L"US" ? Str(L"wHolUS") : Esc(region);
            x += Card(L"&#xE787;", Str(L"wHolidays"), Str(L"wHolidaysDesc"),
                      Combo(L"CalHolidays", hol, { { L"", Fill(Str(L"wHolRegion"), L"{r}", here) }, { L"PL", Str(L"wHolPL") }, { L"US", Str(L"wHolUS") }, { L"none", Str(L"wHolNone") } }));
            x += Section(Str(L"wEvents"));
            if (events.Size() == 0) x += Note(Str(L"wNoEvents"));
            for (uint32_t i = 0; i < events.Size(); i++)
            {
                auto e = events.GetObjectAt(i);
                bool yearly = e.GetNamedBoolean(L"yearly", false);
                std::wstring when = EventDay(e.GetNamedString(L"date", L"").c_str(), yearly);
                std::wstring tm = e.GetNamedString(L"time", L"").c_str();
                if (!tm.empty()) when += L"  \x00B7  " + TimeText(tm);
                when = Esc(when);
                if (yearly) when += L"  \x00B7  " + Str(L"wYearly");
                x += Card(yearly ? L"&#xE8EE;" : L"&#xE787;", Esc(std::wstring(e.GetNamedString(L"title", L"").c_str())), when, IconButton(L"CalDel" + std::to_wstring(i), L"&#xE74D;", Str(L"wEventDel"), true));
            }
            // A new event: what, the day, the time if it has one, and whether it comes back each year.
            x += L"<Border x:Name=\"CalAdd\" Style=\"{StaticResource DbxCardStyle}\" Margin=\"0,4,0,0\">"
                 L"<Grid RowSpacing=\"8\" ColumnSpacing=\"16\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                 L"<Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>"
                 L"<FontIcon Glyph=\"&#xE710;\" FontSize=\"20\" Margin=\"2,0,4,0\" VerticalAlignment=\"Center\"/>"
                 L"<TextBox x:Name=\"CalTitle\" Grid.Column=\"1\" PlaceholderText=\"" + Str(L"wEventTitle") + L"\" AutomationProperties.Name=\"" + Str(L"wEventTitle") + L"\"/>"
                 L"<Grid Grid.Column=\"2\">" + Btn(L"CalAddBtn", Str(L"wEventAdd"), true, true) + L"</Grid>"
                 L"<Grid Tag=\"Flow\" Grid.Row=\"1\" Grid.Column=\"1\" Grid.ColumnSpan=\"2\" ColumnSpacing=\"8\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                 L"<Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>"
                 L"<CalendarDatePicker x:Name=\"CalDate\" PlaceholderText=\"" + Str(L"wEventDate") + L"\" MinWidth=\"170\" AutomationProperties.Name=\"" + Str(L"wEventDate") + L"\"/>"
                 L"<TimePicker x:Name=\"CalTime\" Grid.Column=\"1\" MinWidth=\"0\" AutomationProperties.Name=\"" + Str(L"wEventTime") + L"\"/>"
                 L"<CheckBox x:Name=\"CalYearly\" Grid.Column=\"2\" Content=\"" + Str(L"wYearly") + L"\" MinWidth=\"0\"/></Grid></Grid></Border>";
            return x;
        }

        std::wstring PageColors()
        {
            std::wstring x = StyleCards(L"Def", g.data.GetNamedObject(L"default", JsonObject()), g.data.GetNamedObject(L"defaults", JsonObject()).GetNamedObject(L"style", JsonObject()));
            x += Card(L"&#xE8B3;", Str(L"applyAll"), Str(L"applyAllDesc"), Btn(L"ApplyAll", Str(L"apply")));
            return x;
        }

        std::wstring PageRules()
        {
            auto so = g.data.GetNamedObject(L"sorting", JsonObject());
            bool anyTarget = g.data.GetNamedArray(L"targets", JsonArray()).Size() > 0;
            std::wstring x;
            // Without rules, Sort now makes boxes by type (with a rule for each) instead of doing nothing.
            bool none = so.GetNamedArray(L"rules", JsonArray()).Size() == 0;
            x += Card(L"&#xE8CB;", Str(none ? L"sortTemplate" : L"sortNow"), Str(none ? L"sortTemplateDesc" : L"sortNowDesc"), Btn(L"SortNow", Str(none ? L"sortTemplateButton" : L"sortNowButton"), true, true));
            x += Card(L"&#xE72E;", Str(L"keepSorted"), Str(L"keepSortedDesc"), Toggle(L"KeepSorted", so.GetNamedBoolean(L"keep", false)));
            x += Card(L"&#xE8F4;", Str(L"newTo"), Str(L"newToDesc"), TargetBox(L"NewTo", so.GetNamedNumber(L"newTo", 0), Str(L"newToNone")));
            x += Section(Str(L"rulesList"));
            auto rules = so.GetNamedArray(L"rules", JsonArray());
            if (rules.Size() == 0) x += Note(Str(L"noRules"));
            for (uint32_t i = 0; i < rules.Size(); i++) x += RuleCard(rules.GetObjectAt(i), i, rules.Size());
            x += AddButton(L"AddRule", Str(L"addRule"), anyTarget);
            return x;
        }

        std::wstring PageTabs()
        {
            auto tb = g.data.GetNamedObject(L"tabs", JsonObject());
            std::wstring ts = tb.GetNamedString(L"style", L"pills").c_str();
            std::wstring x = Card(L"&#xE771;", Str(L"tabStyle"), Str(L"tabStyleDesc"),
                      Combo(L"TabStyle", ts, { { L"pills", Str(L"tabPills") }, { L"underline", Str(L"tabUnderline") }, { L"segments", Str(L"tabSegments") } }));
            x += Card(L"&#xE7C9;", Str(L"tabHover"), Str(L"tabHoverDesc"), Toggle(L"TabHover", tb.GetNamedBoolean(L"hoverSwitch", false)));
            x += Card(L"&#xE71B;", Str(L"tabCombine"), Str(L"tabCombineDesc"), Toggle(L"TabCombine", tb.GetNamedBoolean(L"combine", true)));
            return x;
        }

        // A hex alpha + RGB brush string: "#AARRGGBB".
        std::wstring Argb(double a, const wchar_t* rgb)
        {
            wchar_t b[16]; swprintf_s(b, L"#%02X%s", (int)std::lround(std::clamp(a, 0.0, 1.0) * 255.0), rgb); return b;
        }

        // A tiny picture of a preset: two boxes on a wallpaper, one with a single title (its
        // position) and one with two tabs (the tab style), each with the title bar and corners.
        std::wstring PresetPreview(JsonObject const& p)
        {
            std::wstring id = p.GetNamedString(L"id").c_str();
            std::wstring bar = p.GetNamedString(L"titleBar").c_str();
            std::wstring align = p.GetNamedString(L"align").c_str();
            std::wstring tabs = p.GetNamedString(L"tabs").c_str();
            double band = p.GetNamedNumber(L"band"), size = p.GetNamedNumber(L"titleSize"), rad = p.GetNamedNumber(L"radius") * 0.7;
            double fs = size * 0.72, hh = std::round(size * 1.65);
            std::wstring r = Num(rad), hdrBg = bar == L"band" ? Argb(band, L"000000") : bar == L"solid" ? std::wstring(L"#80000000") : std::wstring(L"Transparent");
            std::wstring line = bar == L"line" ? L" BorderBrush=\"#40FFFFFF\" BorderThickness=\"0,0,0,1\"" : L"";
            auto text = [&](const std::wstring& t, bool bold, double op)
            {
                return L"<TextBlock Text=\"" + t + L"\" FontSize=\"" + Num(fs) + L"\"" + (bold ? L" FontWeight=\"SemiBold\"" : L"") + L" Foreground=\"White\" Opacity=\"" + Num(op) + L"\" VerticalAlignment=\"Center\"/>";
            };
            auto icons = L"<StackPanel Grid.Row=\"1\" Orientation=\"Horizontal\" Spacing=\"5\" Margin=\"7,7,0,0\"><Rectangle Width=\"9\" Height=\"9\" RadiusX=\"2\" RadiusY=\"2\" Fill=\"#B3FFFFFF\"/><Rectangle Width=\"9\" Height=\"9\" RadiusX=\"2\" RadiusY=\"2\" Fill=\"#80FFFFFF\"/><Rectangle Width=\"9\" Height=\"9\" RadiusX=\"2\" RadiusY=\"2\" Fill=\"#B3FFFFFF\"/></StackPanel>";
            auto box = [&](const std::wstring& col, const std::wstring& header)
            {
                return L"<Border Grid.Column=\"" + col + L"\" CornerRadius=\"" + r + L"\" Background=\"#B8202020\" BorderBrush=\"#30FFFFFF\" BorderThickness=\"1\"><Grid><Grid.RowDefinitions><RowDefinition Height=\"" + Num(hh) +
                       L"\"/><RowDefinition Height=\"*\"/></Grid.RowDefinitions><Border Background=\"" + hdrBg + L"\" CornerRadius=\"" + r + L"," + r + L",0,0\"" + line + L">" + header + L"</Border>" + icons + L"</Grid></Border>";
            };
            std::wstring single = L"<Grid Margin=\"6,0\">" + std::wstring(L"<TextBlock Text=\"") + Str(L"previewTab1") + L"\" FontSize=\"" + Num(fs) + L"\" FontWeight=\"SemiBold\" Foreground=\"White\" VerticalAlignment=\"Center\" HorizontalAlignment=\"" +
                                 (align == L"left" ? L"Left" : L"Center") + L"\"/></Grid>";
            std::wstring t1 = Str(L"previewTab1"), t2 = Str(L"previewTab2");
            // (The tabs' corners follow the box's, as they do on the desktop.)
            auto tabR = [&](double inset) { return Num(std::clamp((p.GetNamedNumber(L"radius") - inset) * 0.7, 0.0, 9.0)); };
            std::wstring tabRow;
            if (tabs == L"underline")
                tabRow = L"<StackPanel Orientation=\"Horizontal\" Spacing=\"8\" Margin=\"6,0\" VerticalAlignment=\"Center\"><Grid>" + text(t1, true, 1) +
                         L"<Rectangle Height=\"2\" RadiusX=\"1\" RadiusY=\"1\" VerticalAlignment=\"Bottom\" Margin=\"0,0,0,-4\" Fill=\"{ThemeResource AccentFillColorDefaultBrush}\"/></Grid>" + text(t2, false, 0.62) + L"</StackPanel>";
            else if (tabs == L"segments")
                tabRow = L"<Border Background=\"#40000000\" CornerRadius=\"" + tabR(1) + L"\" Padding=\"2\" Margin=\"4,0\" HorizontalAlignment=\"Left\" VerticalAlignment=\"Center\"><StackPanel Orientation=\"Horizontal\" Spacing=\"2\"><Border Background=\"#2EFFFFFF\" CornerRadius=\"" + tabR(3) + L"\" Padding=\"5,0\">" +
                         text(t1, true, 1) + L"</Border><Border Padding=\"5,0\">" + text(t2, false, 0.62) + L"</Border></StackPanel></Border>";
            else
                tabRow = L"<StackPanel Orientation=\"Horizontal\" Spacing=\"2\" Margin=\"4,0\" VerticalAlignment=\"Center\"><Border Background=\"#33FFFFFF\" CornerRadius=\"" + tabR(2) + L"\" Padding=\"5,1\">" + text(t1, true, 1) +
                         L"</Border><Border Padding=\"5,1\">" + text(t2, false, 0.62) + L"</Border></StackPanel>";
            std::wstring x = L"<Button x:Name=\"Preset_" + id + L"\" AutomationProperties.Name=\"" + Str((L"preset_" + id).c_str()) + L"\" Padding=\"6\" Background=\"Transparent\" BorderThickness=\"2\" CornerRadius=\"8\" HorizontalAlignment=\"Stretch\" HorizontalContentAlignment=\"Stretch\" BorderBrush=\"Transparent\">";
            x += L"<StackPanel Spacing=\"6\"><Grid Height=\"92\" CornerRadius=\"5\" Padding=\"10\" ColumnSpacing=\"8\"><Grid.Background><LinearGradientBrush StartPoint=\"0,0\" EndPoint=\"1,1\"><GradientStop Color=\"#FF2F4F7F\" Offset=\"0\"/><GradientStop Color=\"#FFB4643A\" Offset=\"1\"/></LinearGradientBrush></Grid.Background>"
                 L"<Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"1.25*\"/></Grid.ColumnDefinitions>";
            x += box(L"0", single) + box(L"1", tabRow);
            x += L"</Grid><TextBlock Text=\"" + Str((L"preset_" + id).c_str()) + L"\" HorizontalAlignment=\"Center\"/></StackPanel></Button>";
            return x;
        }

        std::wstring PageLook()
        {
            auto lk = g.data.GetNamedObject(L"look", JsonObject());
            std::wstring bar = lk.GetNamedString(L"titleBar", L"band").c_str();
            std::wstring align = lk.GetNamedString(L"align", L"center").c_str();
            auto presets = lk.GetNamedArray(L"presets", JsonArray());
            std::wstring x = Section(Str(L"presets")) + Note(Str(L"presetsDesc"));
            std::vector<std::wstring> tiles;
            for (auto const& v : presets) tiles.push_back(PresetPreview(v.GetObject()));
            x += TileGrid(tiles, 3, 150);
            x += Section(Str(L"fineTune"));
            x += Card(L"&#xE737;", Str(L"titleBar"), Str(L"titleBarDesc"),
                      Combo(L"LookBar", bar, { { L"band", Str(L"barBand") }, { L"solid", Str(L"barSolid") }, { L"line", Str(L"barLine") }, { L"clear", Str(L"barClear") } }));
            x += Card(L"&#xE706;", Str(L"bandStrength"), L"", Percent(L"LookBand", lk.GetNamedNumber(L"band", 0.22), Def(L"look", L"band", 0.22), 0, 60, 1, bar == L"band"));
            x += Card(L"&#xE8E3;", Str(L"titleAlign"), Str(L"titleAlignDesc"), Combo(L"LookAlign", align, { { L"center", Str(L"alignCenter") }, { L"left", Str(L"alignLeft") } }));
            x += Card(L"&#xE8E9;", Str(L"titleSize"), Str(L"titleSizeDesc"), NumSlider(L"LookSize", lk.GetNamedNumber(L"titleSize", 13), 10, 22, 1, L"px", Def(L"look", L"titleSize", 13)));
            x += Card(L"&#xE71A;", Str(L"corners"), Str(L"cornersDesc"), NumSlider(L"LookRadius", lk.GetNamedNumber(L"radius", 8), 0, 20, 1, L"px", Def(L"look", L"radius", 8)));
            x += Card(L"&#xE7B3;", Str(L"titlesHover"), Str(L"titlesHoverDesc"), Toggle(L"TitlesHover", lk.GetNamedBoolean(L"titlesHover", false)));
            x += Card(L"&#xE8CB;", Str(L"scrollHover"), Str(L"scrollHoverDesc"), Toggle(L"ScrollHover", lk.GetNamedBoolean(L"scrollHover", false)));
            std::wstring font = lk.GetNamedString(L"titleFont", L"").c_str(), weight = lk.GetNamedString(L"titleWeight", L"semibold").c_str(), ol = lk.GetNamedString(L"outline", L"").c_str();
            x += Card(L"&#xE8D2;", Str(L"titleFont"), Str(L"titleFontDesc"), FontBox(L"LookFont", font));
            x += Card(L"&#xE8DD;", Str(L"titleWeight"), Str(L"titleWeightDesc"),
                      Combo(L"LookWeight", weight, { { L"light", Str(L"weightLight") }, { L"normal", Str(L"weightNormal") }, { L"semibold", Str(L"weightSemibold") }, { L"bold", Str(L"weightBold") } }));
            x += Card(L"&#xE739;", Str(L"outline"), Str(L"outlineDesc"),
                      Combo(L"LookOutline", ol, { { L"", Str(L"outlineFaint") }, { L"none", Str(L"outlineNone") }, { L"accent", Str(L"outlineAccent") }, { L"box", Str(L"outlineBox") }, { L"white", Str(L"outlineWhite") }, { L"black", Str(L"outlineBlack") } }));
            x += Card(L"&#xE7A8;", Str(L"outlineWidth"), L"", NumSlider(L"LookOutlineW", lk.GetNamedNumber(L"outlineW", 1.0), 0.5, 4, 0.5, L"px", Def(L"look", L"outlineW", 1), ol != L"none"));
            x += Card(L"&#xE712;", Str(L"titleButtons"), Str(L"titleButtonsDesc"), Toggle(L"TitleButtons", lk.GetNamedBoolean(L"titleButtons", false)));
            return x;
        }

        std::wstring PageTouches()
        {
            auto ex = g.data.GetNamedObject(L"extras", JsonObject());
            std::wstring x = Card(L"&#xE8CB;", Str(L"smoothScroll"), Str(L"smoothScrollDesc"), Toggle(L"ExSmooth", ex.GetNamedBoolean(L"smoothScroll", true)));
            x += Card(L"&#xE8B3;", Str(L"dragCount"), Str(L"dragCountDesc"), Toggle(L"ExCount", ex.GetNamedBoolean(L"dragCount", true)));
            x += Card(L"&#xE7C4;", Str(L"liftBox"), Str(L"liftBoxDesc"), Toggle(L"ExLift", ex.GetNamedBoolean(L"liftBox", true)));
            x += Card(L"&#xE71E;", Str(L"ctrlWheel"), Str(L"ctrlWheelDesc"), Toggle(L"ExWheel", ex.GetNamedBoolean(L"ctrlWheel", true)));
            return x;
        }

        std::wstring PageRollup()
        {
            auto ru = g.data.GetNamedObject(L"rollup", JsonObject());
            std::wstring rv = ru.GetNamedString(L"reveal", L"hover").c_str();
            std::wstring x = Card(L"&#xE70E;", Str(L"rollupEdges"), Str(L"rollupEdgesDesc"), Toggle(L"RollEdges", ru.GetNamedBoolean(L"edges", true)));
            x += Card(L"&#xE8B0;", Str(L"reveal"), Str(L"revealDesc"),
                      Combo(L"RollReveal", rv, { { L"hover", Str(L"revealHover") }, { L"delay", Str(L"revealDelay") }, { L"click", Str(L"revealClick") } }));
            x += Card(L"&#xE8B5;", Str(L"dblclick"), Str(L"dblclickDesc"), Toggle(L"RollDbl", ru.GetNamedBoolean(L"doubleClick", true)));
            return x;
        }

        std::wstring PageIcons()
        {
            auto ic = g.data.GetNamedObject(L"icons", JsonObject());
            std::wstring x = Card(L"&#xE790;", Str(L"tint"), Str(L"tintDesc"), TintBox(L"IconTint", ic.GetNamedString(L"tint", L"").c_str(), false));
            x += Card(L"&#xE706;", Str(L"tintStrength"), L"",
                      Percent(L"IconTintS", ic.GetNamedNumber(L"tintStrength", 1.0), Def(L"icons", L"tintStrength", 1.0), 10));
            x += Card(L"&#xE7F4;", Str(L"iconsDesktop"), Str(L"iconsDesktopDesc"), Toggle(L"IconDesk", ic.GetNamedBoolean(L"desktop", false)));
            x += EachBox(L"eachBox", [](JsonObject const& o, std::wstring const& id) { return TintBox(L"Tint" + id, o.GetNamedString(L"tint", L"").c_str(), true); });
            return x;
        }

        // ------------------------------------------------------------ Look > Selection
        // What the page shows is worked out here from the settings as sent by the core (`select`);
        // a change made here is put into them at once, so the sample follows a slider.
        JsonObject SelData() { return g.data.GetNamedObject(L"select", JsonObject()); }

        std::wstring AccentRgb()
        {
            auto c = winrt::Windows::UI::ViewManagement::UISettings().GetColorValue(winrt::Windows::UI::ViewManagement::UIColorType::Accent);
            wchar_t b[16]; swprintf_s(b, L"%02X%02X%02X", c.R, c.G, c.B); return b;
        }

        // A color setting as RRGGBB ("" for gray). "box" has no box here: the accent, as on the desktop.
        std::wstring SelRgb(const std::wstring& pick)
        {
            if (pick.empty()) return L"";
            return pick[0] == L'#' && pick.size() == 7 ? pick.substr(1) : AccentRgb();
        }

        // The mark of an icon pointed at or selected, as `paint_mark` (highlight.rs) draws it on
        // the desktop: fill and line as #AARRGGBB.
        struct SelMark { std::wstring fill, line; double width, radius; };
        SelMark SelMarkOf(JsonObject const& s, bool selected, bool bright)
        {
            std::wstring color = s.GetNamedString(L"color", L"").c_str(), hover = s.GetNamedString(L"hoverColor", L"same").c_str();
            std::wstring rgb = SelRgb(selected || hover == L"same" ? color : hover);
            bool gray = rgb.empty();
            double a = selected ? s.GetNamedNumber(L"strength", 0.25) : s.GetNamedNumber(L"hover", 0.12) * (gray ? 0.125 / 0.12 : 1.0);
            if (selected && bright && s.GetNamedBoolean(L"brighten", true)) a += gray ? 0.075 : 0.08;
            std::wstring ol = s.GetNamedString(L"outline", L"none").c_str();
            bool line = ol == L"always" || (ol == L"selected" && selected);
            double la = !line ? 0.0 : gray ? (selected ? 0.376 : 0.226) : (selected ? 0.9 : 0.55);
            const wchar_t* c = gray ? L"FFFFFF" : rgb.c_str();
            return { Argb(a, c), Argb(la, c), line ? s.GetNamedNumber(L"outlineW", 1.0) : 0.0, s.GetNamedNumber(L"radius", 8.0) };
        }

        std::wstring SelWallpaper()
        {
            return L"<Grid.Background><LinearGradientBrush StartPoint=\"0,0\" EndPoint=\"1,1\"><GradientStop Color=\"#FF2F4F7F\" Offset=\"0\"/><GradientStop Color=\"#FFB4643A\" Offset=\"1\"/></LinearGradientBrush></Grid.Background>";
        }

        const std::pair<const wchar_t*, const wchar_t*> kSelIcons[] = {
            { L"&#xE91B;", L"#FF5DCAA5" }, { L"&#xE8B7;", L"#FFEF9F27" }, { L"&#xE70B;", L"#FFAFA9EC" }, { L"&#xE8D6;", L"#FFF0997B" }, { L"&#xE7FC;", L"#FF97C459" } };

        std::wstring SelIcon(int i, double size, const std::wstring& name)
        {
            return L"<Border" + (name.empty() ? std::wstring() : L" x:Name=\"" + name + L"\"") + L" Width=\"" + Num(size) + L"\" Height=\"" + Num(size) + L"\" CornerRadius=\"" + Num(size / 6) + L"\" Background=\"" + kSelIcons[i].second +
                   L"\" HorizontalAlignment=\"Center\"><FontIcon Glyph=\"" + kSelIcons[i].first + L"\" FontSize=\"" + Num(size * 0.55) + L"\" Foreground=\"#E6101820\"/></Border>";
        }

        // A preset: an icon pointed at and one selected.
        std::wstring SelPresetPreview(JsonObject const& p)
        {
            std::wstring id = p.GetNamedString(L"id").c_str();
            auto item = [&](int i, bool selected)
            {
                auto m = SelMarkOf(p, selected, false);
                bool grow = !selected && p.GetNamedString(L"anim", L"") == L"grow";
                return L"<Grid Width=\"46\" Height=\"54\"><Border CornerRadius=\"" + Num(m.radius * 0.75) + L"\" Background=\"" + m.fill + L"\" BorderBrush=\"" + m.line + L"\" BorderThickness=\"" + Num(m.width) +
                       L"\"/><StackPanel VerticalAlignment=\"Center\" Spacing=\"6\">" + SelIcon(i, grow ? 29 : 26, L"") + L"<Border Width=\"26\" Height=\"4\" CornerRadius=\"2\" Background=\"#D9FFFFFF\"/></StackPanel></Grid>";
            };
            return L"<Button x:Name=\"SelPreset_" + id + L"\" Padding=\"6\" Background=\"Transparent\" BorderThickness=\"2\" BorderBrush=\"Transparent\" CornerRadius=\"8\" HorizontalAlignment=\"Stretch\" HorizontalContentAlignment=\"Stretch\" AutomationProperties.Name=\"" +
                   Str((L"selP_" + id).c_str()) + L"\"><StackPanel Spacing=\"6\"><Grid Height=\"84\" CornerRadius=\"5\">" + SelWallpaper() +
                   L"<StackPanel Orientation=\"Horizontal\" Spacing=\"6\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\">" + item(1, false) + item(0, true) + L"</StackPanel></Grid><TextBlock Text=\"" +
                   Str((L"selP_" + id).c_str()) + L"\" HorizontalAlignment=\"Center\"/></StackPanel></Button>";
        }

        std::wstring PageSelect()
        {
            auto s = SelData();
            auto pct = [&](const wchar_t* name, const wchar_t* key, double d) { return Percent(name, s.GetNamedNumber(key, d), Def(L"select", key, d), 0, 100, 1); };
            auto px = [&](const wchar_t* name, const wchar_t* key, double d, double mn, double mx, double step) { return NumSlider(name, s.GetNamedNumber(key, d), mn, mx, step, L"px", Def(L"select", key, d)); };
            // The sample: icons to point at and click.
            std::wstring x = L"<Grid CornerRadius=\"8\" Height=\"148\" x:Name=\"SelSample\">" + SelWallpaper() + L"<Viewbox StretchDirection=\"DownOnly\"><StackPanel Orientation=\"Horizontal\" Spacing=\"8\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\">";
            for (int i = 0; i < 5; i++)
            {
                std::wstring n = std::to_wstring(i);
                x += L"<Grid x:Name=\"SelItem" + n + L"\" Width=\"92\" Height=\"100\" Background=\"Transparent\"><Border x:Name=\"SelHov" + n + L"\" Opacity=\"0\"/><Border x:Name=\"SelOn" + n + L"\" Opacity=\"0\"/><StackPanel VerticalAlignment=\"Center\" Spacing=\"7\">" +
                     SelIcon(i, 48, L"SelIcon" + n) + L"<TextBlock Text=\"" + Str((L"selS" + std::to_wstring(i + 1)).c_str()) + L"\" FontSize=\"12\" Foreground=\"White\" HorizontalAlignment=\"Center\"/></StackPanel></Grid>";
            }
            x += L"</StackPanel></Viewbox></Grid>" + Caption(Str(L"selTry"), L"1,2,0,0");
            x += Section(Str(L"selStyles"));
            std::vector<std::wstring> tiles;
            for (auto const& v : s.GetNamedArray(L"presets", JsonArray())) tiles.push_back(SelPresetPreview(v.GetObject()));
            x += TileGrid(tiles, (int)(std::max)(tiles.size(), (size_t)1), 112);
            std::wstring ol = s.GetNamedString(L"outline", L"none").c_str(), an = s.GetNamedString(L"anim", L"fade").c_str();
            x += Section(Str(L"selSecHover"));
            x += Card(L"&#xE7C9;", Str(L"selHoverColor"), L"", SelColorBox(L"SelHoverColor", s.GetNamedString(L"hoverColor", L"same").c_str(), true));
            x += Card(L"&#xE706;", Str(L"selHoverS"), L"", pct(L"SelHover", L"hover", 0.12));
            x += Section(Str(L"selSecSel"));
            x += Card(L"&#xE790;", Str(L"selColor"), L"", SelColorBox(L"SelColor", s.GetNamedString(L"color", L"").c_str(), false));
            x += Card(L"&#xE706;", Str(L"selStrength"), L"", pct(L"SelStrength", L"strength", 0.25));
            x += Card(L"&#xE7C9;", Str(L"selBright"), L"", Toggle(L"SelBright", s.GetNamedBoolean(L"brighten", true)));
            x += Section(Str(L"selSecShape"));
            x += Card(L"&#xE71A;", Str(L"selRadius"), L"", px(L"SelRadius", L"radius", 8.0, 0, 20, 1));
            x += Card(L"&#xE739;", Str(L"outline"), Str(L"selOutlineDesc"),
                      Combo(L"SelOutline", ol, { { L"none", Str(L"outlineNone") }, { L"selected", Str(L"selOlSel") }, { L"always", Str(L"selOlAll") } }));
            x += Card(L"&#xE7A8;", Str(L"outlineWidth"), L"", px(L"SelOutlineW", L"outlineW", 1.0, 0.5, 4, 0.5));
            x += Card(L"&#xE768;", Str(L"selAnim"), Str(L"selAnimDesc"),
                      Combo(L"SelAnim", an, { { L"none", Str(L"tintNone") }, { L"fade", Str(L"selFade") }, { L"grow", Str(L"selGrow") } }));
            x += Card(L"&#xE8B7;", Str(L"selDrop"), Str(L"selDropDesc"), Toggle(L"SelDrop", s.GetNamedBoolean(L"drop", true)));
            // The rectangle: its own, with its own picture.
            x += Section(Str(L"selSecBand")) + Note(Str(L"selBandNote"));
            x += L"<Grid CornerRadius=\"8\" Height=\"112\" Margin=\"0,0,0,4\">" + SelWallpaper() + L"<Viewbox StretchDirection=\"DownOnly\"><Grid><StackPanel Orientation=\"Horizontal\" Spacing=\"44\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\">";
            for (int i = 0; i < 5; i++) x += SelIcon(i, 44, L"");
            x += L"</StackPanel><Border x:Name=\"SelBandDemo\" Width=\"248\" Height=\"76\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\"/></Grid></Viewbox></Grid>";
            x += Card(L"&#xE790;", Str(L"selBandColor"), L"", SelColorBox(L"SelBandColor", s.GetNamedString(L"bandColor", L"accent").c_str(), true));
            x += Card(L"&#xE706;", Str(L"selBandStrength"), L"", pct(L"SelBandStrength", L"bandStrength", 0.30));
            x += Card(L"&#xE71A;", Str(L"selBandRadius"), L"", px(L"SelBandRadius", L"bandRadius", 2.0, 0, 20, 1));
            x += Card(L"&#xE739;", Str(L"selBandLine"), L"", Toggle(L"SelBandLine", s.GetNamedBoolean(L"bandLine", true)));
            return x;
        }

        // Blend into wallpaper: its own page (it was on Icons, under the tint, and the Home tile
        // named after it opened Icons, round 11).
        std::wstring PageBlend()
        {
            auto ic = g.data.GetNamedObject(L"icons", JsonObject());
            std::wstring x = Card(L"&#xE81E;", Str(L"blend"), Str(L"blendDesc"), Toggle(L"IconBlend", ic.GetNamedBoolean(L"blend", false)));
            x += Card(L"&#xE8B9;", Str(L"blendStrength"), L"",
                      Percent(L"IconBlendS", ic.GetNamedNumber(L"blendStrength", 0.8), Def(L"icons", L"blendStrength", 0.8), 10));
            x += Card(L"&#xE7F4;", Str(L"iconsDesktop"), Str(L"iconsDesktopDesc"), Toggle(L"IconDesk", ic.GetNamedBoolean(L"desktop", false)));
            x += Card(L"&#xE8A9;", Str(L"blendBoxes"), Str(L"blendBoxesDesc"), Toggle(L"IconBlendBoxes", ic.GetNamedBoolean(L"blendBoxes", true)));
            x += Card(L"&#xE7C9;", Str(L"fullHover"), Str(L"fullHoverDesc"), Toggle(L"IconFullHover", ic.GetNamedBoolean(L"fullHover", true)));
            x += Card(L"&#xE7F8;", Str(L"fullActive"), Str(L"fullActiveDesc"), Toggle(L"IconFullActive", ic.GetNamedBoolean(L"fullActive", true)));
            x += EachBox(L"eachBox", [](JsonObject const& o, std::wstring const& id)
            {
                return Combo(L"Blend" + id, o.GetNamedString(L"blend", L"").c_str(), { { L"", Str(L"blendAll") }, { L"on", Str(L"blendOn") }, { L"off", Str(L"blendOff") } });
            });
            return x;
        }

        // About: what Deskboxes is, how it works and why it is quick (round 11).
        std::wstring PageAbout()
        {
            std::wstring x;
            auto part = [&](const wchar_t* glyph, const wchar_t* head, const wchar_t* body)
            {
                x += L"<Border Style=\"{StaticResource DbxPanelStyle}\">"
                     L"<Grid ColumnSpacing=\"16\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                     L"<FontIcon Glyph=\"" + std::wstring(glyph) + L"\" FontSize=\"20\" VerticalAlignment=\"Top\" Margin=\"0,2,0,0\" Foreground=\"{ThemeResource AccentTextFillColorPrimaryBrush}\"/>"
                     L"<StackPanel Grid.Column=\"1\" Spacing=\"4\"><TextBlock Text=\"" + Str(head) + L"\" Style=\"{StaticResource BodyStrongTextBlockStyle}\"/>"
                     L"<TextBlock Text=\"" + Str(body) + L"\" TextWrapping=\"Wrap\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/></StackPanel></Grid></Border>";
            };
            x += Section(Str(L"aboutHowHead"));
            part(L"&#xE8A9;", L"aboutFilesHead", L"aboutFiles");
            part(L"&#xE7F4;", L"aboutDrawHead", L"aboutDraw");
            part(L"&#xE8B7;", L"aboutShellHead", L"aboutShell");
            x += Section(Str(L"aboutFastHead"));
            part(L"&#xE945;", L"aboutRustHead", L"aboutRust");
            part(L"&#xE9D9;", L"aboutGpuHead", L"aboutGpu");
            part(L"&#xE916;", L"aboutLazyHead", L"aboutLazy");
            part(L"&#xE72E;", L"aboutSafeHead", L"aboutSafe");
            x += VersionLine();
            return x;
        }

        // Report a bug (round 20): the repository's bug form, opened with the version and Windows
        // filled in, and the logs folder (what to attach).
        std::wstring RegText(const wchar_t* value)
        {
            wchar_t buf[128]{};
            DWORD sz = sizeof(buf);
            if (RegGetValueW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", value, RRF_RT_REG_SZ, nullptr, buf, &sz) != ERROR_SUCCESS) return L"";
            return buf;
        }

        // As winver says it: "Windows 11 25H2 (OS Build 26200.7171)".
        std::wstring WindowsText()
        {
            std::wstring build = RegText(L"CurrentBuild");
            DWORD ubr = 0, sz = sizeof(ubr);
            RegGetValueW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", L"UBR", RRF_RT_REG_DWORD, nullptr, &ubr, &sz);
            std::wstring x = _wtoi(build.c_str()) >= 22000 ? L"Windows 11" : L"Windows 10";
            std::wstring dv = RegText(L"DisplayVersion");
            if (!dv.empty()) x += L" " + dv;
            if (!build.empty()) x += L" (OS Build " + build + (ubr ? L"." + std::to_wstring(ubr) : std::wstring()) + L")";
            return x;
        }

        std::wstring UrlPart(const std::wstring& s)
        {
            int n = WideCharToMultiByte(CP_UTF8, 0, s.c_str(), (int)s.size(), nullptr, 0, nullptr, nullptr);
            std::string u(n, '\0');
            WideCharToMultiByte(CP_UTF8, 0, s.c_str(), (int)s.size(), u.data(), n, nullptr, nullptr);
            const wchar_t* hex = L"0123456789ABCDEF";
            std::wstring o;
            for (unsigned char c : u)
            {
                if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '.' || c == '_' || c == '~')
                    o += (wchar_t)c;
                else
                {
                    o += L'%';
                    o += hex[c >> 4];
                    o += hex[c & 15];
                }
            }
            return o;
        }

        std::wstring AppVersion()
        {
            return std::wstring(g.data.GetNamedObject(L"app", JsonObject()).GetNamedString(L"version", L"").c_str());
        }

        std::wstring BugUrl()
        {
            return L"https://github.com/deskboxes/deskboxes/issues/new?template=bug_report.yml&version=" + UrlPart(AppVersion()) + L"&windows=" + UrlPart(WindowsText());
        }

        std::wstring LogsDir()
        {
            wchar_t buf[MAX_PATH]{};
            if (!GetEnvironmentVariableW(L"LOCALAPPDATA", buf, MAX_PATH)) return L"";
            return std::wstring(buf) + L"\\Deskboxes\\logs";
        }

        std::wstring PageBug()
        {
            std::wstring x = Card(L"&#xE8A7;", Str(L"bugForm"), Str(L"bugFormDesc"), Btn(L"BugForm", Str(L"bugFormButton"), true, true));
            x += Card(L"&#xE8B7;", Str(L"bugLogs"), Str(L"bugLogsDesc"), Btn(L"BugLogs", Str(L"bugLogsButton")));
            x += L"<TextBlock Text=\"Deskboxes " + Esc(AppVersion()) + L" · " + Esc(WindowsText()) + L"\" Style=\"{StaticResource DbxCaptionTextStyle}\" Margin=\"1,12,0,0\" IsTextSelectionEnabled=\"True\"/>";
            return x;
        }

        std::wstring PageAz()
        {
            auto az = g.data.GetNamedObject(L"az", JsonObject());
            std::wstring x = Card(L"&#xE8C4;", Str(L"azBar"), Str(L"azBarDesc"), Toggle(L"AzBar", az.GetNamedBoolean(L"letterBar", true)));
            x += Card(L"&#xE8EC;", Str(L"azTags"), Str(L"azTagsDesc"), Toggle(L"AzTags", az.GetNamedBoolean(L"letterTags", true)));
            x += EachBox(L"azBoxes", [](JsonObject const& o, std::wstring const& id) { return Toggle(L"Az" + id, o.GetNamedBoolean(L"az", false)); });
            return x;
        }

        std::wstring PageHide()
        {
            auto h = g.data.GetNamedObject(L"hide", JsonObject());
            std::wstring x = Card(L"&#xE91B;", Str(L"hideDbl"), Str(L"hideDblDesc"), Toggle(L"HideDbl", h.GetNamedBoolean(L"doubleClick", false)));
            x += EachBox(L"hideBoxes", [](JsonObject const& o, std::wstring const& id) { return Toggle(L"Stay" + id, o.GetNamedBoolean(L"stayVisible", false)); });
            return x;
        }

        std::wstring PageFolder()
        {
            auto fb = g.data.GetNamedObject(L"folderBoxes", JsonObject());
            std::wstring x;
            int i = 0;
            for (auto const& e : fb.GetNamedArray(L"known", JsonArray()))
            {
                auto o = e.GetObject();
                x += Card(L"&#xE8B7;", Esc(std::wstring(o.GetNamedString(L"name").c_str())), Esc(std::wstring(o.GetNamedString(L"path").c_str())),
                          Btn(L"FbNew" + std::to_wstring(i++), Str(L"fbMake")));
            }
            x += Section(Str(L"fbList"));
            auto list = fb.GetNamedArray(L"list", JsonArray());
            if (list.Size() == 0) x += Note(Str(L"fbNone"));
            for (auto const& e : list)
            {
                auto o = e.GetObject();
                x += Card(L"&#xE8A9;", Esc(std::wstring(o.GetNamedString(L"title").c_str())), Esc(std::wstring(o.GetNamedString(L"path").c_str())), L"");
            }
            return x;
        }

        std::wstring PageAbove()
        {
            auto a = g.data.GetNamedObject(L"above", JsonObject());
            std::wstring hk = a.GetNamedString(L"hotkey", L"win+shift+d").c_str(), corner = a.GetNamedString(L"corner", L"").c_str();
            std::wstring keys = Combo(L"AboveKey", hk, { { L"", Str(L"aboveNone") }, { L"win+shift+d", L"Win + Shift + D" }, { L"ctrl+alt+d", L"Ctrl + Alt + D" },
                                                         { L"ctrl+shift+space", L"Ctrl + Shift + Space" }, { L"ctrl+alt+b", L"Ctrl + Alt + B" } });
            std::wstring x = Card(L"&#xE765;", Str(L"aboveKey"), Str(L"aboveKeyDesc"), keys);
            if (!hk.empty() && !a.GetNamedBoolean(L"hotkeyOk", true))
                x += L"<InfoBar IsOpen=\"True\" IsClosable=\"False\" Severity=\"Warning\" Message=\"" + Str(L"aboveKeyTaken") + L"\"/>";
            std::wstring corners = Combo(L"AboveCorner", corner, { { L"", Str(L"aboveNone") }, { L"tl", Str(L"cornerTL") }, { L"tr", Str(L"cornerTR") }, { L"bl", Str(L"cornerBL") }, { L"br", Str(L"cornerBR") } });
            x += Card(L"&#xE7C4;", Str(L"aboveCorner"), Str(L"aboveCornerDesc"), corners);
            x += Card(L"&#xE706;", Str(L"aboveDim"), Str(L"aboveDimDesc"), Toggle(L"AboveDim", a.GetNamedBoolean(L"dim", true)));
            x += Card(L"&#xE8A0;", Str(L"aboveSide"), Str(L"aboveSideDesc"), Toggle(L"AboveSide", a.GetNamedBoolean(L"sidebar", true)));
            x += Card(L"&#xE768;", Str(L"aboveTry"), Str(L"aboveTryDesc"), Btn(L"AboveNow", Str(L"aboveTry"), true, true));
            return x;
        }

        // Desktop pages: on or off, the pages themselves, how to go from page to page, the slide.
        std::wstring PagePages()
        {
            auto p = g.data.GetNamedObject(L"pages", JsonObject());
            auto on = [&](const wchar_t* k) { return p.GetNamedBoolean(k, true); };
            std::wstring x = Card(L"&#xE7C4;", Str(L"pagesOn"), Str(L"pagesOnDesc"), Toggle(L"PgOn", on(L"enabled")));
            // The pages, in order: show, rename, move, delete; and a new one.
            x += Section(Str(L"pagesList"));
            auto list = p.GetNamedArray(L"list", JsonArray());
            double cur = p.GetNamedNumber(L"current", 0);
            uint32_t n = list.Size();
            for (uint32_t i = 0; i < n; ++i)
            {
                auto o = list.GetObjectAt(i);
                double id = o.GetNamedNumber(L"id");
                std::wstring s = std::to_wstring((long long)id);
                std::wstring desc = Fill(Fill(Str(L"pagesCount"), L"{b}", std::to_wstring((long long)o.GetNamedNumber(L"boxes"))), L"{i}", std::to_wstring((long long)o.GetNamedNumber(L"icons")));
                if (id == cur) desc = Str(L"pagesCurrent") + L"  \x00B7  " + desc;
                std::wstring ctl = L"<StackPanel Orientation=\"Horizontal\" Spacing=\"4\" HorizontalAlignment=\"Right\">";
                ctl += id == cur ? std::wstring() : Btn(L"PgGo" + s, Str(L"pagesGo"));
                ctl += IconButton(L"PgRen" + s, L"&#xE8AC;", Str(L"pagesRename"), true);
                ctl += IconButton(L"PgUp" + s, L"&#xE70E;", Str(L"pagesUp"), i > 0);
                ctl += IconButton(L"PgDown" + s, L"&#xE70D;", Str(L"pagesDown"), i + 1 < n);
                ctl += IconButton(L"PgDel" + s, L"&#xE74D;", Str(L"pagesDelete"), n > 1);
                ctl += L"</StackPanel>";
                x += Card(id == cur ? L"&#xE7C4;" : L"&#xE737;", std::to_wstring(i + 1) + L".  " + Esc(std::wstring(o.GetNamedString(L"name", L"").c_str())), desc, ctl);
            }
            x += AddButton(L"PgNew", Str(L"pagesNew"));
            std::wstring nf = p.GetNamedString(L"newFiles", L"current").c_str();
            x += Card(L"&#xE8E5;", Str(L"pagesNewFiles"), Str(L"pagesNewFilesDesc"),
                      Combo(L"PgNewFiles", nf == L"first" ? L"first" : L"current", { { L"current", Str(L"pagesNewCurrent") }, { L"first", Str(L"pagesNewFirst") } }));
            // Going from page to page.
            x += Section(Str(L"pagesSwitch"));
            x += Card(L"&#xE765;", Str(L"pagesAltKeys"), Str(L"pagesAltKeysDesc"), Toggle(L"PgAlt", on(L"altKeys")));
            x += Card(L"&#xE7C9;", Str(L"pagesSwipe"), Str(L"pagesSwipeDesc"), Toggle(L"PgSwipe", on(L"swipe")));
            x += Card(L"&#xE962;", Str(L"pagesMiddle"), L"", Toggle(L"PgMiddle", on(L"middleDrag")));
            x += Card(L"&#xE962;", Str(L"pagesBoth"), L"", Toggle(L"PgBoth", on(L"bothDrag")));
            x += Card(L"&#xE8A0;", Str(L"pagesEdgePull"), L"", Toggle(L"PgEdgePull", on(L"edgePull")));
            x += Card(L"&#xE8AB;", Str(L"pagesEdgeDrag"), Str(L"pagesEdgeDragDesc"), Toggle(L"PgEdgeDrag", on(L"edgeDrag")));
            // The slide.
            x += Section(Str(L"pagesLook"));
            x += Card(L"&#xE916;", Str(L"pagesAnimate"), Str(L"pagesAnimateDesc"), Toggle(L"PgAnimate", on(L"animate")));
            x += Card(L"&#xE945;", Str(L"pagesBounce"), L"", Toggle(L"PgBounce", on(L"bounce")));
            x += Card(L"&#xE8EC;", Str(L"pagesShowName"), Str(L"pagesShowNameDesc"), Toggle(L"PgShowName", on(L"showName")));
            // Several screens (only once a second one was seen).
            if (p.GetNamedNumber(L"screens", 1) > 1)
            {
                x += Section(Str(L"pagesScreens"));
                x += Note(Str(L"pagesScreensNote"));
                x += Card(L"&#xE7F4;", Str(L"pagesScreenNotice"), Str(L"pagesScreenNoticeDesc"), Toggle(L"PgScreenNotice", on(L"screenNotice")));
            }
            return x;
        }

        std::wstring PageSaved()
        {
            auto sv = g.data.GetNamedObject(L"saved", JsonObject());
            std::wstring x = Card(L"&#xE74E;", Str(L"saveNow"), Str(L"saveNowDesc"), Btn(L"SaveNow", Str(L"saveNowButton"), true, true));
            x += Card(L"&#xE700;", Str(L"savedInMenu"), Str(L"savedInMenuDesc"), Toggle(L"SavedMenu", sv.GetNamedBoolean(L"inMenu", true)));
            auto list = [&](const wchar_t* key, const wchar_t* title, bool del)
            {
                x += Section(Str(title));
                auto a = sv.GetNamedArray(key, JsonArray());
                if (a.Size() == 0) x += Note(Str(L"noSaved"));
                for (auto const& e : a)
                {
                    auto o = e.GetObject();
                    std::wstring id = std::to_wstring((long long)o.GetNamedNumber(L"id"));
                    std::wstring ctl = L"<StackPanel Orientation=\"Horizontal\" Spacing=\"4\">" + Btn(L"Restore" + id, Str(L"restoreButton"));
                    if (del) ctl += IconButton(L"DelSaved" + id, L"&#xE74D;", Str(L"deleteSaved"), true);
                    ctl += L"</StackPanel>";
                    x += Card(L"&#xE81C;", Esc(std::wstring(o.GetNamedString(L"when").c_str())), Str(L"boxesN") + std::to_wstring((long long)o.GetNamedNumber(L"boxes")), ctl);
                }
            };
            list(L"list", L"savedList", true);
            list(L"backups", L"backupsList", false);
            // Everything to one file, and back (another PC).
            x += Section(Str(L"transfer"));
            x += Card(L"&#xEDE1;", Str(L"exportAll"), Str(L"exportAllDesc"), Btn(L"ExportAll", Str(L"exportButton")));
            x += Card(L"&#xE8B5;", Str(L"importAll"), Str(L"importAllDesc"), Btn(L"ImportAll", Str(L"importButton")));
            return x;
        }

        std::wstring PageSearch()
        {
            auto se = g.data.GetNamedObject(L"search", JsonObject());
            std::wstring x = Card(L"&#xE721;", Str(L"searchField"), Str(L"searchFieldDesc"), Toggle(L"SearchField", se.GetNamedBoolean(L"field", true)));
            x += Card(L"&#xE765;", Str(L"typeSearch"), Str(L"typeSearchDesc"), Toggle(L"TypeSearch", se.GetNamedBoolean(L"typeToSearch", true)));
            x += Card(L"&#xE8FD;", Str(L"searchResults"), Str(L"searchResultsDesc"), Toggle(L"SearchResults", se.GetNamedBoolean(L"results", true)));
            x += Card(L"&#xED1A;", Str(L"searchHideToggle"), Str(L"searchHideToggleDesc"), Toggle(L"SearchHideToggle", se.GetNamedBoolean(L"hideToggle", true)));
            std::wstring pos = se.GetNamedString(L"position", L"bottom").c_str();
            x += Card(L"&#xE8A0;", Str(L"searchPosition"), Str(L"searchPositionDesc"),
                      Combo(L"SearchPosition", pos == L"top" ? L"top" : L"bottom", { { L"bottom", Str(L"searchBottom") }, { L"top", Str(L"searchTop") } }));
            return x;
        }

        std::wstring PageLocks()
        {
            auto app = g.data.GetNamedObject(L"app", JsonObject());
            return Card(L"&#xE72E;", Str(L"lockAll"), Str(L"lockAllShort"), Toggle(L"LockAll", app.GetNamedBoolean(L"lockAll", false)));
        }

        std::wstring PagePrivacy()
        {
            auto app = g.data.GetNamedObject(L"app", JsonObject());
            return Card(L"&#xED1A;", Str(L"privacyAllow"), Str(L"privacyAllowDesc"), Toggle(L"Privacy", app.GetNamedBoolean(L"privacy", true)));
        }

        std::wstring ExeDir()
        {
            static const std::wstring dir = []
            {
                wchar_t p[MAX_PATH]{};
                GetModuleFileNameW(nullptr, p, MAX_PATH);
                std::wstring s = p;
                return s.substr(0, s.find_last_of(L'\\'));
            }();
            return dir;
        }

        // The clip of a feature (settings/CLIP.mp4, CLIP_l.mp4 in the light theme), if there is one.
        // (Looked for once each: a page's markup is made again on every refresh.)
        bool HasClip(const wchar_t* clip)
        {
            if (!clip) return false;
            static std::map<std::wstring, bool> known;
            auto [it, added] = known.try_emplace(clip, false);
            if (added) it->second = GetFileAttributesW((ExeDir() + L"\\settings\\" + clip + L".mp4").c_str()) != INVALID_FILE_ATTRIBUTES;
            return it->second;
        }

        // A feature's picture, filling a rounded frame: res/settings/NAME.jpg in the dark theme,
        // NAME_l.jpg in the light one (drawn scenes, made by tools/art). `corner`: the CornerRadius.
        // `clip` (with `key`, naming the elements Clip_KEY and ClipG_KEY): the feature's clip, which
        // WireClip plays over the picture while the pointer is on it; its first frame is the picture.
        std::wstring Pic(const std::wstring& name, const std::wstring& size, const wchar_t* corner = L"8", const wchar_t* clip = nullptr, const std::wstring& key = L"")
        {
            bool anim = HasClip(clip);
            // With a clip, the picture is its first frame and is loaded at its own size (440 wide
            // on a tile, 1280 on a page), as the clip's frames are, so both are scaled the same
            // way (see ClipDevice); without, Windows loads it at the size it shows at.
            std::wstring decode = !anim ? L"" : name.rfind(L"t_", 0) == 0 ? L" DecodePixelWidth=\"440\"" : L" DecodePixelWidth=\"1280\"";
            auto img = [&](const wchar_t* theme, const std::wstring& file)
            { return std::wstring(L"<ResourceDictionary x:Key=\"") + theme + L"\"><BitmapImage x:Key=\"Pic\" UriSource=\"ms-appx:///settings/" + file + L".jpg\"" + decode + L"/></ResourceDictionary>"; };
            // The picture; with a clip, it lies over the video (named Still_KEY) covering exactly
            // what the video does (inside the outline, which is drawn apart over both), so nothing
            // moves when one gives way to the other.
            std::wstring x = L"<Border " + (anim ? L"x:Name=\"Still_" + key + L"\" IsHitTestVisible=\"False\" Margin=\"1\"" : size) + L" CornerRadius=\"" + corner + L"\"" +
                   (anim ? L"" : L" BorderBrush=\"{ThemeResource CardStrokeColorDefaultBrush}\" BorderThickness=\"1\"") + L">"
                   L"<Border.Resources><ResourceDictionary><ResourceDictionary.ThemeDictionaries>" + img(L"Default", name) + img(L"Dark", name) + img(L"Light", name + L"_l") +
                   L"</ResourceDictionary.ThemeDictionaries></ResourceDictionary></Border.Resources>"
                   L"<Border.Background><ImageBrush ImageSource=\"{ThemeResource Pic}\" Stretch=\"UniformToFill\" AlignmentY=\"Center\"/></Border.Background></Border>";
            if (!anim) return x;
            // The clip's frames (Clip_KEY, its name in the tag) in a brush like the picture's,
            // under it: transparent until a frame of it shows (see WireClip).
            return L"<Grid x:Name=\"ClipG_" + key + L"\" " + size + L">" +
                   L"<Border Margin=\"1\" CornerRadius=\"" + corner + L"\" Background=\"{ThemeResource CardBackgroundFillColorSecondaryBrush}\"/>"
                   L"<Border x:Name=\"Clip_" + key + L"\" Tag=\"" + clip + L"\" Margin=\"1\" CornerRadius=\"" + corner + L"\" IsHitTestVisible=\"False\" Opacity=\"0\">"
                   L"<Border.Background><ImageBrush Stretch=\"UniformToFill\" AlignmentY=\"Center\"/></Border.Background></Border>" + x +
                   L"<Border IsHitTestVisible=\"False\" CornerRadius=\"" + corner + L"\" BorderBrush=\"{ThemeResource CardStrokeColorDefaultBrush}\" BorderThickness=\"1\"/></Grid>";
        }

        // A key as a keycap.
        std::wstring Key(const std::wstring& k)
        {
            return L"<Border Background=\"{ThemeResource ControlFillColorDefaultBrush}\" BorderBrush=\"{ThemeResource ControlStrokeColorDefaultBrush}\" BorderThickness=\"1,1,1,2\" CornerRadius=\"4\" Padding=\"8,2\" MinWidth=\"28\">"
                   L"<TextBlock Text=\"" + k + L"\" FontSize=\"12\" HorizontalAlignment=\"Center\"/></Border>";
        }

        // Home: what Deskboxes is (a picture of it), quick actions, every feature as a tile with
        // its picture (click: its page; a switch where the feature has one) and the shortcuts.
        struct Tile { const wchar_t* page; const wchar_t* pic; const wchar_t* title; const wchar_t* desc; const wchar_t* scope; const wchar_t* key; };
        const Tile kTiles[] = {
            { L"tabs", L"tabs", L"pageTabs", L"tileTabs", nullptr, nullptr },
            { L"rollup", L"rollup", L"pageRollup", L"tileRollup", nullptr, nullptr },
            { L"rules", L"rules", L"pageRules", L"tileRules", nullptr, nullptr },
            { L"az", L"az", L"pageAz", L"tileAz", nullptr, nullptr },
            { L"blend", L"blend", L"blend", L"tileBlend", L"icons", L"blend" },
            { L"colors", L"colors", L"pageColors", L"tileColors", nullptr, nullptr },
            { L"folder", L"folder", L"pageFolder", L"tileFolder", nullptr, nullptr },
            { L"above", L"above", L"pageAbove", L"tileAbove", nullptr, nullptr },
            { L"hide", L"hide", L"pageHide", L"tileHide", L"hide", L"doubleClick" },
            { L"saved", L"saved", L"pageSaved", L"tileSaved", nullptr, nullptr },
            { L"pages", L"pages", L"pagePages", L"tilePages", L"pages", L"enabled" },
            { L"search", L"search", L"pageSearch", L"tileSearch", L"search", L"field" },
            { L"locks", L"locks", L"pageLocks", L"tileLocks", L"app", L"lockAll" },
            { L"privacy", L"privacy", L"pagePrivacy", L"tilePrivacy", L"app", L"privacy" },
        };

        bool TileOn(const Tile& t)
        {
            if (!t.scope) return false;
            std::wstring sc = t.scope, k = t.key;
            if (sc == L"app") return g.data.GetNamedObject(L"app", JsonObject()).GetNamedBoolean(k == L"lockAll" ? L"lockAll" : L"privacy", k != L"lockAll");
            bool def = sc == L"search" || sc == L"pages";
            return g.data.GetNamedObject(t.scope, JsonObject()).GetNamedBoolean(t.key, def);
        }

        // A count on Home (a number over its name); with `target`, a button to that page.
        std::wstring Stat(const wchar_t* key, size_t n, const wchar_t* label, const wchar_t* target, int row, int col)
        {
            std::wstring pos = L" Grid.Row=\"" + std::to_wstring(row) + L"\" Grid.Column=\"" + std::to_wstring(col) + L"\"";
            std::wstring body = L"<StackPanel VerticalAlignment=\"Center\"><TextBlock x:Name=\"StatN_" + std::wstring(key) + L"\" Text=\"" + std::to_wstring(n) +
                                L"\" Style=\"{StaticResource SubtitleTextBlockStyle}\"/><TextBlock Text=\"" + Str(label) +
                                L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" TextTrimming=\"CharacterEllipsis\"/></StackPanel>";
            if (!target)
                return L"<Border" + pos + L" Style=\"{StaticResource DbxTilePanelStyle}\" Padding=\"16,8\">" + body + L"</Border>";
            return L"<Button x:Name=\"Stat_" + std::wstring(target) + L"\"" + pos + L" AutomationProperties.Name=\"" + Str(label) +
                   L"\" Style=\"{StaticResource DbxTileButtonStyle}\" VerticalContentAlignment=\"Center\" Padding=\"16,8\">"
                   L"<Grid><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>" + body +
                   L"<FontIcon Grid.Column=\"1\" Glyph=\"&#xE76C;\" FontSize=\"12\" VerticalAlignment=\"Center\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\"/></Grid></Button>";
        }

        // "#RRGGBB" as its parts; false: not a color.
        bool Rgb(const std::wstring& hex, int& r, int& gr, int& b)
        {
            if (hex.size() != 7 || hex[0] != L'#') return false;
            unsigned v = 0;
            if (swscanf_s(hex.c_str() + 1, L"%x", &v) != 1) return false;
            r = (v >> 16) & 255; gr = (v >> 8) & 255; b = v & 255;
            return true;
        }

        // Home's map of the desktop page: the wallpaper (set by WireHome) and the boxes where
        // they are, in their colors, each a button to its group on the Boxes page. Drawn at the
        // screen's own size (DIPs, as the boxes' rects are) and scaled down to the card.
        std::wstring DeskMap()
        {
            auto desk = g.data.GetNamedObject(L"desk", JsonObject());
            double W = desk.GetNamedNumber(L"w", 0), H = desk.GetNamedNumber(L"h", 0);
            if (W < 100 || H < 100) return L"";
            auto num = [](double v) { return std::to_wstring((long long)std::lround(v)); };
            // What reads at the map's size (~420 wide): ~11 px text, hairline outlines.
            double font = W / 40, line = std::max(1.0, W / 700), corner = W / 150;
            std::wstring wall = desk.GetNamedString(L"color", L"#000000").c_str();
            std::wstring x = L"<Border Background=\"" + Esc(wall) + L"\" CornerRadius=\"6\" BorderBrush=\"{ThemeResource CardStrokeColorDefaultBrush}\" BorderThickness=\"1\">"
                             L"<Viewbox Stretch=\"Uniform\"><Grid Width=\"" + num(W) + L"\" Height=\"" + num(H) + L"\">"
                             L"<Border x:Name=\"MapWall\" Tag=\"" + Esc(std::wstring(desk.GetNamedString(L"wallpaper", L"").c_str())) + L"|" +
                             num(desk.GetNamedNumber(L"pos", 4)) + L"\"/><Canvas>";
            auto boxes = g.data.GetNamedArray(L"boxes", JsonArray());
            for (auto const& v : boxes)
            {
                auto o = v.GetObject();
                auto rc = o.GetNamedArray(L"rect", JsonArray());
                if (rc.Size() != 4) continue;
                double bx = rc.GetNumberAt(0), by = rc.GetNumberAt(1), bw = rc.GetNumberAt(2), bh = rc.GetNumberAt(3);
                if (bw < 1 || bh < 1) continue;
                // The box's background as the desktop shows it (its open tab's color, the theme's).
                unsigned argb = 0xD0202020;
                swscanf_s(o.GetNamedString(L"fill", L"#D0202020").c_str(), L"#%x", &argb);
                int a = argb >> 24, r = (argb >> 16) & 255, gr = (argb >> 8) & 255, b = argb & 255;
                bool lightBox = o.GetNamedBoolean(L"light", false);
                wchar_t fill[16], over[16];
                swprintf_s(fill, L"#%02X%02X%02X%02X", a, r, gr, b);
                swprintf_s(over, L"#%02X%02X%02X%02X", std::min(255, a + 0x30), std::min(255, r + 24), std::min(255, gr + 24), std::min(255, b + 24));
                std::wstring text = lightBox ? L"#E6000000" : L"#F2FFFFFF";
                std::wstring title = Esc(std::wstring(o.GetNamedString(L"title", L"").c_str()));
                std::wstring id = num(o.GetNamedNumber(L"id"));
                x += L"<Button x:Name=\"MapBox_" + id + L"\" AutomationProperties.Name=\"" + title + L"\" Canvas.Left=\"" + num(bx) + L"\" Canvas.Top=\"" + num(by) +
                     L"\" Width=\"" + num(bw) + L"\" Height=\"" + num(bh) + L"\" Padding=\"" + num(font * 0.6) + L"\" CornerRadius=\"" + num(corner) +
                     L"\" BorderThickness=\"" + num(line) + L"\" HorizontalContentAlignment=\"Stretch\" VerticalContentAlignment=\"Top\" UseSystemFocusVisuals=\"True\">"
                     L"<Button.Resources>"
                     L"<SolidColorBrush x:Key=\"ButtonBackground\" Color=\"" + fill + L"\"/><SolidColorBrush x:Key=\"ButtonBackgroundPointerOver\" Color=\"" + over + L"\"/>"
                     L"<SolidColorBrush x:Key=\"ButtonBackgroundPressed\" Color=\"" + fill + L"\"/>"
                     L"<SolidColorBrush x:Key=\"ButtonBorderBrush\" Color=\"#40FFFFFF\"/><SolidColorBrush x:Key=\"ButtonBorderBrushPointerOver\" Color=\"#E6FFFFFF\"/>"
                     L"<SolidColorBrush x:Key=\"ButtonBorderBrushPressed\" Color=\"#99FFFFFF\"/>"
                     L"<SolidColorBrush x:Key=\"ButtonForeground\" Color=\"" + text + L"\"/><SolidColorBrush x:Key=\"ButtonForegroundPointerOver\" Color=\"" + text + L"\"/>"
                     L"<SolidColorBrush x:Key=\"ButtonForegroundPressed\" Color=\"" + text + L"\"/>"
                     L"</Button.Resources>";
                auto tabs = o.GetNamedArray(L"tabs", JsonArray());
                if (tabs.Size() < 2)
                    x += L"<TextBlock Text=\"" + title + L"\" FontSize=\"" + num(font) + L"\" FontWeight=\"SemiBold\" TextTrimming=\"CharacterEllipsis\"/></Button>";
                else
                {
                    // Its tabs across its title, the open one filled.
                    uint32_t active = (uint32_t)o.GetNamedNumber(L"active", 0);
                    x += L"<Grid ColumnSpacing=\"" + num(font * 0.2) + L"\" Margin=\"" + num(-font * 0.3) + L"\"><Grid.ColumnDefinitions>";
                    for (uint32_t i = 0; i < tabs.Size(); ++i) x += L"<ColumnDefinition Width=\"*\"/>";
                    x += L"</Grid.ColumnDefinitions>";
                    for (uint32_t i = 0; i < tabs.Size(); ++i)
                    {
                        auto tb = tabs.GetObjectAt(i);
                        int tr = lightBox ? 0 : 255, tg = tr, tbv = tr;
                        std::wstring tc = tb.GetNamedString(L"color", L"").c_str();
                        bool own = Rgb(tc, tr, tg, tbv);
                        wchar_t pill[16];
                        swprintf_s(pill, L"#%02X%02X%02X%02X", own ? (i == active ? 0xE6 : 0x59) : i == active ? 0x33 : 0x10, tr, tg, tbv);
                        bool onLight = own && i == active ? 0.2126 * tr + 0.7152 * tg + 0.0722 * tbv > 150 : lightBox;
                        x += L"<Border Grid.Column=\"" + num(i) + L"\" Background=\"" + pill + L"\" CornerRadius=\"" + num(corner * 0.6) + L"\" Padding=\"" + num(font * 0.3) + L"," + num(font * 0.15) +
                             L"\"><TextBlock Text=\"" + Esc(std::wstring(tb.GetNamedString(L"title", L"").c_str())) + L"\" FontSize=\"" + num(font * 0.78) + L"\" FontWeight=\"" + (i == active ? L"SemiBold" : L"Normal") +
                             L"\" Opacity=\"" + (i == active ? L"1" : L"0.75") + L"\" Foreground=\"" + (onLight ? L"#E6000000" : L"#F2FFFFFF") + L"\" HorizontalAlignment=\"Center\" TextTrimming=\"CharacterEllipsis\"/></Border>";
                    }
                    x += L"</Grid></Button>";
                }
            }
            x += L"</Canvas>";
            if (boxes.Size() == 0)
                x += L"<Border Background=\"#99000000\" CornerRadius=\"" + num(corner * 2) + L"\" Padding=\"" + num(font) + L"," + num(font * 0.5) +
                     L"\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\"><TextBlock Text=\"" + Str(L"homeMapEmpty") + L"\" FontSize=\"" + num(font * 1.3) + L"\" Foreground=\"White\"/></Border>";
            x += L"</Grid></Viewbox></Border>";
            return x;
        }

        std::wstring PageHome()
        {
            auto app = g.data.GetNamedObject(L"app", JsonObject());
            // The picture with the name over it.
            std::wstring x = L"<Grid Height=\"230\" Margin=\"0,0,0,8\">" + Pic(L"home", L"", L"8") +
                             L"<Border CornerRadius=\"8\"><Border.Background><LinearGradientBrush StartPoint=\"0,0.5\" EndPoint=\"1,0.5\">"
                             L"<GradientStop Color=\"#F0141414\" Offset=\"0\"/><GradientStop Color=\"#C8141414\" Offset=\"0.42\"/><GradientStop Color=\"#00141414\" Offset=\"0.8\"/></LinearGradientBrush></Border.Background></Border>"
                             L"<StackPanel VerticalAlignment=\"Center\" HorizontalAlignment=\"Left\" MaxWidth=\"380\" Margin=\"28,0,24,0\" Spacing=\"2\">"
                             L"<TextBlock Text=\"Deskboxes\" Style=\"{StaticResource TitleLargeTextBlockStyle}\" Foreground=\"White\"/>"
                             L"<TextBlock Text=\"" + Str(L"homeTag") + L"\" Foreground=\"#E6FFFFFF\" TextWrapping=\"Wrap\"/>"
                             L"<TextBlock Text=\"" + Esc(std::wstring(app.GetNamedString(L"version", L"").c_str())) + L"\" Foreground=\"#B3FFFFFF\" Style=\"{StaticResource CaptionTextBlockStyle}\" Margin=\"0,4,0,0\"/>"
                             L"</StackPanel></Grid>";
            // A downloaded update: say so here too, with its button.
            {
                auto st = g.data.GetNamedObject(L"update", JsonObject()).GetNamedObject(L"status", JsonObject());
                if (st.GetNamedString(L"state", L"") == L"ready")
                    x += L"<InfoBar IsOpen=\"True\" IsClosable=\"False\" Severity=\"Informational\" Margin=\"0,0,0,8\" Title=\"" +
                         Fill(Str(L"updReady"), L"{v}", Esc(st.GetNamedString(L"latest", L"").c_str())) + L"\" Message=\"" + Str(L"updReadyDesc") +
                         L"\"><InfoBar.ActionButton><Button x:Name=\"HomeUpdate\" Style=\"{StaticResource AccentButtonStyle}\" Content=\"" + Str(L"updRestart") + L"\"/></InfoBar.ActionButton></InfoBar>";
            }
            // Quick actions.
            auto action = [](const wchar_t* name, const wchar_t* glyph, const wchar_t* text, bool accent)
            {
                return std::wstring(L"<Button x:Name=\"") + name + L"\"" + (accent ? L" Style=\"{StaticResource AccentButtonStyle}\"" : L"") +
                       L" AutomationProperties.Name=\"" + Str(text) + L"\"><StackPanel Orientation=\"Horizontal\" Spacing=\"8\"><FontIcon Glyph=\"" + glyph + L"\" FontSize=\"14\"/><TextBlock Text=\"" + Str(text) + L"\"/></StackPanel></Button>";
            };
            auto rules = g.data.GetNamedObject(L"sorting", JsonObject()).GetNamedArray(L"rules", JsonArray());
            x += L"<Grid Tag=\"Flow\" ColumnSpacing=\"8\" Margin=\"0,4,0,0\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                 L"<Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions><Grid>" + action(L"HomeSort", L"&#xE8CB;", rules.Size() ? L"sortNowButtonLong" : L"sortTemplateButtonLong", true) +
                 L"</Grid><Grid Grid.Column=\"1\">" + action(L"HomeSave", L"&#xE74E;", L"saveNow", false) + L"</Grid><Grid Grid.Column=\"2\">" + action(L"HomeRules", L"&#xE71C;", L"pageRules", false) + L"</Grid></Grid>";
            // Your desktop: the page's map and the counts (every page's boxes and icons).
            {
                auto pages = g.data.GetNamedObject(L"pages", JsonObject());
                auto list = pages.GetNamedArray(L"list", JsonArray());
                size_t nBoxes = 0, nIcons = 0;
                for (auto const& v : list)
                {
                    auto o = v.GetObject();
                    nBoxes += (size_t)o.GetNamedNumber(L"boxes", 0);
                    nIcons += (size_t)o.GetNamedNumber(L"icons", 0);
                }
                if (list.Size() == 0) nBoxes = g.data.GetNamedArray(L"boxes", JsonArray()).Size();
                std::wstring map = DeskMap();
                x += Section(Str(L"homeDesktop"));
                x += L"<Grid ColumnSpacing=\"8\"" + std::wstring(map.empty() ? L"" : L" Tag=\"Flow|476\"") + L"><Grid.ColumnDefinitions><ColumnDefinition Width=\"3*\"/><ColumnDefinition Width=\"2*\"/></Grid.ColumnDefinitions>"
                     L"<Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"Auto\"/></Grid.RowDefinitions>";
                if (!map.empty())
                    x += L"<Border Style=\"{StaticResource DbxTilePanelStyle}\" Padding=\"12\">"
                         L"<StackPanel Spacing=\"8\">" + map + (g.data.GetNamedArray(L"boxes", JsonArray()).Size() ? L"<TextBlock Text=\"" + Str(L"homeMapHint") +
                         L"\" Style=\"{StaticResource DbxCaptionTextStyle}\"/>" : L"") + L"</StackPanel></Border>";
                x += std::wstring(L"<Grid Grid.Column=\"") + (map.empty() ? L"0\" Grid.ColumnSpan=\"2" : L"1") + L"\" RowSpacing=\"8\" ColumnSpacing=\"8\">"
                     L"<Grid.RowDefinitions><RowDefinition Height=\"*\"/><RowDefinition Height=\"*\"/></Grid.RowDefinitions>"
                     L"<Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>" +
                     Stat(L"boxes", nBoxes, L"statBoxes", L"boxes", 0, 0) + Stat(L"icons", nIcons, L"statIcons", nullptr, 0, 1) +
                     Stat(L"pages", std::max<size_t>(1, list.Size()), L"statPages", L"pages", 1, 0) + Stat(L"rules", rules.Size(), L"statRules", L"rules", 1, 1) + L"</Grid></Grid>";
            }
            // Features.
            x += Section(Str(L"navFeatures"));
            // The tiles fill the row (Wire sets ItemWidth from the width; at least 230 each), so
            // their right edge lines up with the banner's. The -8 takes back the last one's gap.
            x += L"<VariableSizedWrapGrid x:Name=\"Tiles\" Orientation=\"Horizontal\" ItemWidth=\"230\" ItemHeight=\"206\" Margin=\"0,0,-8,0\">";
            // How many of a feature there are, beside its name (none: nothing shown).
            auto count = [&](const std::wstring& tag) -> size_t
            {
                if (tag == L"rules") return rules.Size();
                if (tag == L"saved") return g.data.GetNamedObject(L"saved", JsonObject()).GetNamedArray(L"list", JsonArray()).Size();
                if (tag == L"folder") return g.data.GetNamedObject(L"folderBoxes", JsonObject()).GetNamedArray(L"list", JsonArray()).Size();
                return 0;
            };
            for (auto const& t : kTiles)
            {
                std::wstring tag = t.page, title = Str(t.title), desc = Str(t.desc);
                // The button is the tile's background and click target; the picture and the text lie
                // over it and let clicks through. The switch (not in the button, so switching it doesn't
                // open the page) has its own column in the title row, so it never covers the
                // description however the text wraps (it was placed over the tile at a fixed spot and
                // ran into the description with larger text, round 10).
                // The tile's own clip, at its picture's size (the page's big one, shrunk by the player,
                // came out softer than the picture); the big one where a tile has none.
                std::wstring clip = std::wstring(L"t_") + t.pic;
                if (!HasClip(clip.c_str())) clip = t.pic;
                x += L"<Grid x:Name=\"TileG_" + tag + L"\" Margin=\"0,0,8,8\">"
                     L"<Button x:Name=\"Tile_" + tag + L"\" AutomationProperties.Name=\"" + title + L"\" AutomationProperties.HelpText=\"" + desc +
                     L"\" Style=\"{StaticResource DbxTileButtonStyle}\" Padding=\"0\"/>"
                     L"<Grid Margin=\"1\"><Grid.RowDefinitions><RowDefinition Height=\"123\"/><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"*\"/></Grid.RowDefinitions>"
                     L"<Grid IsHitTestVisible=\"False\">" + Pic(std::wstring(L"t_") + t.pic, L"", L"7,7,0,0", clip.c_str(), L"t_" + tag) + L"</Grid>"
                     L"<Grid Grid.Row=\"1\" Margin=\"14,10,10,0\" ColumnSpacing=\"8\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"*\"/><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"Auto\"/></Grid.ColumnDefinitions>"
                     L"<TextBlock Text=\"" + title + L"\" Style=\"{StaticResource BodyStrongTextBlockStyle}\" VerticalAlignment=\"Center\" TextTrimming=\"CharacterEllipsis\" IsHitTestVisible=\"False\"/>";
                if (size_t n = count(tag))
                    x += L"<Border Grid.Column=\"1\" Background=\"{ThemeResource SubtleFillColorSecondaryBrush}\" CornerRadius=\"9\" Padding=\"7,1\" MinWidth=\"20\" VerticalAlignment=\"Center\" IsHitTestVisible=\"False\">"
                         L"<TextBlock x:Name=\"Badge_" + tag + L"\" Text=\"" + std::to_wstring(n) + L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" HorizontalAlignment=\"Center\"/></Border>";
                if (t.scope)
                    x += L"<ToggleSwitch x:Name=\"HomeT_" + tag + L"\" AutomationProperties.Name=\"" + title + L"\" Grid.Column=\"2\" OnContent=\"\" OffContent=\"\" MinWidth=\"0\" Width=\"40\" VerticalAlignment=\"Center\" Margin=\"0,-12,0,-12\"" +
                         std::wstring(TileOn(t) ? L" IsOn=\"True\"" : L"") + L"/>";
                else
                    x += L"<FontIcon Grid.Column=\"2\" Glyph=\"&#xE76C;\" FontSize=\"12\" VerticalAlignment=\"Center\" Margin=\"0,0,6,0\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" IsHitTestVisible=\"False\"/>";
                x += L"</Grid><TextBlock Grid.Row=\"2\" Margin=\"14,2,14,10\" Text=\"" + desc + L"\" Style=\"{StaticResource CaptionTextBlockStyle}\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\""
                     L" TextWrapping=\"Wrap\" MaxLines=\"2\" TextTrimming=\"CharacterEllipsis\" IsHitTestVisible=\"False\"/></Grid></Grid>";
            }
            x += L"</VariableSizedWrapGrid>";
            // Shortcuts: small cards, two to a row, what it does over its keys (side by side, a long
            // "how" squeezed the name into three lines).
            auto row = [](const std::wstring& what, const std::wstring& keys)
            {
                return L"<StackPanel Spacing=\"6\" VerticalAlignment=\"Center\"><TextBlock Text=\"" + what + L"\" TextWrapping=\"Wrap\"/>"
                       L"<StackPanel Orientation=\"Horizontal\" Spacing=\"4\">" + keys + L"</StackPanel></StackPanel>";
            };
            auto words = [](const wchar_t* key)
            {
                return L"<TextBlock Text=\"" + Str(key) + L"\" Foreground=\"{ThemeResource TextFillColorSecondaryBrush}\" VerticalAlignment=\"Center\"/>";
            };
            auto rollup = g.data.GetNamedObject(L"rollup", JsonObject());
            bool hide = g.data.GetNamedObject(L"hide", JsonObject()).GetNamedBoolean(L"doubleClick", false);
            // Searching is typing; Ctrl+F does the same and comes second (round 11: two rows read as
            // if Ctrl+F were for searching from inside an app).
            std::vector<std::wstring> rows = { row(Str(L"scSearch"), words(L"scTypeHow") + words(L"scOr") + Key(L"Ctrl") + Key(L"F")),
                                               row(Str(L"scUndo"), Key(L"Ctrl") + Key(L"Z")), row(Str(L"scRedo"), Key(L"Ctrl") + Key(L"Y")),
                                               row(Str(L"scRename"), Key(L"F2")) };
            if (rollup.GetNamedBoolean(L"doubleClick", true)) rows.push_back(row(Str(L"scRoll"), words(L"scRollHow")));
            if (hide) rows.push_back(row(Str(L"scHide"), words(L"scHideHow")));
            {
                std::wstring hk = g.data.GetNamedObject(L"above", JsonObject()).GetNamedString(L"hotkey", L"win+shift+d").c_str();
                if (!hk.empty())
                {
                    std::wstring caps;
                    size_t at = 0;
                    while (at <= hk.size())
                    {
                        size_t e = hk.find(L'+', at);
                        if (e == std::wstring::npos) e = hk.size();
                        std::wstring k = hk.substr(at, e - at);
                        if (!k.empty()) k[0] = towupper(k[0]);
                        caps += Key(k);
                        at = e + 1;
                    }
                    rows.push_back(row(Str(L"scAbove"), caps));
                }
            }
            if (g.data.GetNamedObject(L"pages", JsonObject()).GetNamedBoolean(L"enabled", true) && g.data.GetNamedObject(L"pages", JsonObject()).GetNamedBoolean(L"altKeys", true))
                rows.push_back(row(Str(L"scPages"), Key(L"Alt") + Key(L"&#x2190;") + Key(L"&#x2192;")));
            rows.push_back(row(Str(L"scBoxMenu"), words(L"scBoxMenuHow")));
            std::vector<std::wstring> cards;
            for (auto const& c : rows) cards.push_back(L"<Border Style=\"{StaticResource DbxTilePanelStyle}\" Padding=\"16,12\">" + c + L"</Border>");
            x += L"<StackPanel x:Name=\"HomeMore\">" + Section(Str(L"shortcutsHead")) +
                 TileGrid(cards, 2, 220) + L"</StackPanel>";
            return x;
        }

        // The pages, in the navigation's order. `group`: under the Look entry; `feature`: under
        // the Features heading, with a picture and what it does at the top (`hero`).
        struct Page { const wchar_t* tag; const wchar_t* title; const wchar_t* glyph; std::wstring (*build)(); bool group; bool feature; const wchar_t* hero; const wchar_t* pic; };
        const Page kPages[] = {
            { L"home", L"pageHome", L"&#xE80F;", PageHome, false, false, nullptr, nullptr },
            { L"general", L"pageGeneral", L"&#xE713;", PageGeneral, false, false, nullptr, nullptr },
            { L"updates", L"updates", L"&#xE895;", PageUpdates, false, false, nullptr, nullptr },
            { L"look", L"pageStyles", L"&#xE737;", PageLook, true, false, L"heroLook", L"look" },
            { L"colors", L"pageColors", L"&#xE790;", PageColors, true, false, L"colorsDesc", L"colors" },
            { L"icons", L"pageIcons", L"&#xE8B9;", PageIcons, true, false, L"iconsDesc", L"icons" },
            { L"select", L"pageSelect", L"&#xE8B3;", PageSelect, true, false, L"heroSelect", nullptr },
            { L"touches", L"pageTouches", L"&#xE945;", PageTouches, true, false, L"touchesDesc", nullptr },
            { L"boxes", L"pageBoxes", L"&#xE8A9;", PageBoxes, false, false, L"boxesDesc", L"boxes" },
            { L"widgets", L"pageWidgets", L"&#xECA5;", PageWidgets, false, false, L"heroWidgets", nullptr },
            { L"tabs", L"pageTabs", L"&#xE8F1;", PageTabs, false, true, L"heroTabs", L"tabs" },
            { L"rollup", L"pageRollup", L"&#xE70E;", PageRollup, false, true, L"heroRollup", L"rollup" },
            { L"rules", L"pageRules", L"&#xE8CB;", PageRules, false, true, L"rulesIntro", L"rules" },
            { L"az", L"pageAz", L"&#xE8D2;", PageAz, false, true, L"heroAz", L"az" },
            { L"blend", L"blend", L"&#xE81E;", PageBlend, false, true, L"heroBlend", L"blend" },
            { L"folder", L"pageFolder", L"&#xE8B7;", PageFolder, false, true, L"heroFolder", L"folder" },
            { L"above", L"pageAbove", L"&#xE8A0;", PageAbove, false, true, L"heroAbove", L"above" },
            { L"hide", L"pageHide", L"&#xE91B;", PageHide, false, true, L"heroHide", L"hide" },
            { L"saved", L"pageSaved", L"&#xE81C;", PageSaved, false, true, L"heroSaved", L"saved" },
            { L"pages", L"pagePages", L"&#xE7C4;", PagePages, false, true, L"heroPages", L"pages" },
            { L"search", L"pageSearch", L"&#xE721;", PageSearch, false, true, L"heroSearch", L"search" },
            { L"locks", L"pageLocks", L"&#xE72E;", PageLocks, false, true, L"heroLocks", L"locks" },
            { L"privacy", L"pagePrivacy", L"&#xED1A;", PagePrivacy, false, true, L"heroPrivacy", L"privacy" },
            { L"bug", L"pageBug", L"&#xEBE8;", PageBug, false, false, L"bugIntro", nullptr },
            { L"about", L"pageAbout", L"&#xE946;", PageAbout, false, false, L"aboutIntro", nullptr },
        };

        // A page's top: a picture of the feature on a desktop, and what it does beside it.
        std::wstring Hero(const Page* p)
        {
            if (!p->pic)
                return L"<TextBlock Text=\"" + Str(p->hero) + L"\" Style=\"{StaticResource DbxNoteTextStyle}\" Margin=\"1,0,0,16\"/>";
            // The picture as wide as the page (its clip playing; see WireClip), scaled down with
            // the window, and what the feature does under it.
            return L"<StackPanel Spacing=\"12\" Margin=\"0,0,0,20\"><Viewbox StretchDirection=\"DownOnly\" HorizontalAlignment=\"Left\" MaxWidth=\"928\">" +
                   Pic(p->pic, L"Width=\"928\" Height=\"522\"", L"8", p->pic, L"hero") +
                   L"</Viewbox><Grid ColumnSpacing=\"16\"><Grid.ColumnDefinitions><ColumnDefinition Width=\"Auto\"/><ColumnDefinition Width=\"*\"/></Grid.ColumnDefinitions>"
                   L"<FontIcon Glyph=\"" + std::wstring(p->glyph) + L"\" FontSize=\"24\" VerticalAlignment=\"Top\" Margin=\"0,2,0,0\" Foreground=\"{ThemeResource AccentTextFillColorPrimaryBrush}\"/>"
                   L"<TextBlock Grid.Column=\"1\" Text=\"" + Str(p->hero) + L"\" TextWrapping=\"Wrap\" Style=\"{StaticResource BodyTextBlockStyle}\"/></Grid></StackPanel>";
        }

        const Page* CurrentPage()
        {
            const Page* cur = &kPages[0];
            for (auto const& p : kPages)
                if (g.page == p.tag) cur = &p;
            return cur;
        }

        // A page: its title, fixed at the top as in Windows Settings, over its cards in a
        // scroller. `standalone`: a XAML document of its own (a page switch puts it into the
        // navigation view that is there). `animate`: the cards start hidden and SwitchPage brings
        // them in as Windows Settings does (the title changes at once; the cards rise into place).
        // (One animation for the whole page: per-card entrance transitions started late, after the
        // page had already been drawn once, so it blinked and the pictures popped.)
        std::wstring PageXaml(const Page* cur, bool animate)
        {
            std::wstring x = L"<Grid";
            x += L" xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" xmlns:x=\"http://schemas.microsoft.com/winfx/2006/xaml\"";
            x += L"><Grid.RowDefinitions><RowDefinition Height=\"Auto\"/><RowDefinition Height=\"*\"/></Grid.RowDefinitions>"
                 L"<TextBlock x:Name=\"PageTitle\" Text=\"" + Str(cur->title) + L"\" Style=\"{StaticResource TitleTextBlockStyle}\" AutomationProperties.HeadingLevel=\"Level1\" Margin=\"36,12,36,16\" MaxWidth=\"1000\" HorizontalAlignment=\"Stretch\" TextTrimming=\"CharacterEllipsis\"/>";
            x += L"<ScrollViewer x:Name=\"Scroll\" Grid.Row=\"1\" VerticalScrollBarVisibility=\"Auto\" ZoomMode=\"Disabled\">";
            // In a Grid: straight in the ScrollViewer, a page narrower than MaxWidth was placed by
            // its own width and then stretched, so it sat off to the right in a wide window.
            // (PageMove inside a plain Grid: the scroller moves its content's composition visual, and
            // Rise moves PageMove's; one element's visual for both crashed the window. Transparent,
            // not empty: the gaps between cards catch the wheel too.)
            x += L"<Grid Background=\"Transparent\"><Grid x:Name=\"PageMove\"><StackPanel x:Name=\"PageBody\" Spacing=\"4\" Margin=\"36,0,36,36\" MaxWidth=\"1000\"";
            x += animate ? L" Opacity=\"0\">" : L">";
            if (animate)
                x += L"<StackPanel.OpacityTransition><ScalarTransition Duration=\"0:0:0.083\"/></StackPanel.OpacityTransition>";
            if (cur->hero) x += Hero(cur);
            x += cur->build();
            return x + L"</StackPanel></Grid></Grid></ScrollViewer></Grid>";
        }

        std::wstring BuildXaml(const std::wstring& page)
        {
            const Page* cur = CurrentPage();
            // A build not published on GitHub says so beside the title (update.rs `beta`).
            std::wstring beta;
            if (g.data.GetNamedObject(L"app", JsonObject()).GetNamedBoolean(L"beta", false))
                beta = L"<Border Background=\"#FFA500\" CornerRadius=\"4\" Padding=\"6,1,6,2\" VerticalAlignment=\"Center\">"
                       L"<TextBlock Text=\"BETA\" Foreground=\"Black\" FontSize=\"11\" FontWeight=\"SemiBold\"/></Border>";
            std::wstring x = LR"(<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">
<Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="*"/></Grid.RowDefinitions>
<Grid x:Name="TitleBar" Height="48" Background="Transparent"><StackPanel Orientation="Horizontal" Spacing="12" Margin="16,0,0,0" VerticalAlignment="Center">
<Image Source="ms-appx:///deskboxes.png" Width="16" Height="16"/><TextBlock Text=")" + Str(L"title") + LR"(" Style="{StaticResource CaptionTextBlockStyle}" VerticalAlignment="Center"/>)" + beta + LR"(</StackPanel></Grid>
<NavigationView x:Name="Nav" Grid.Row="1" PaneDisplayMode="Left" IsBackButtonVisible="Collapsed" IsSettingsVisible="False" IsPaneToggleButtonVisible="False" OpenPaneLength="250" IsTitleBarAutoPaddingEnabled="False">
<NavigationView.AutoSuggestBox><AutoSuggestBox x:Name="Find" PlaceholderText=")" + Str(L"findPlaceholder") + LR"(" QueryIcon="Find" AutomationProperties.Name=")" + Str(L"findPlaceholder") + LR"("/></NavigationView.AutoSuggestBox>
<NavigationView.MenuItems>)";
            auto item = [cur](const Page& p)
            {
                return L"<NavigationViewItem Tag=\"" + std::wstring(p.tag) + L"\" Content=\"" + Str(p.title) + L"\"" + Sel(&p == cur) +
                       L"><NavigationViewItem.Icon><FontIcon Glyph=\"" + p.glyph + L"\"/></NavigationViewItem.Icon></NavigationViewItem>";
            };
            bool groupDone = false, headerDone = false;
            for (auto const& p : kPages)
            {
                if (p.group)
                {
                    if (groupDone) continue;
                    groupDone = true;
                    // Look: an entry that opens to its pages (open while one of them is shown).
                    x += L"<NavigationViewItem Tag=\"\" Content=\"" + Str(L"pageLook") + L"\" SelectsOnInvoked=\"False\"" +
                         std::wstring(cur->group || g.lookOpen ? L" IsExpanded=\"True\"" : L"") +
                         L"><NavigationViewItem.Icon><FontIcon Glyph=\"&#xE771;\"/></NavigationViewItem.Icon><NavigationViewItem.MenuItems>";
                    for (auto const& c : kPages)
                        if (c.group) x += item(c);
                    x += L"</NavigationViewItem.MenuItems></NavigationViewItem>";
                    continue;
                }
                if (p.feature && !headerDone)
                {
                    headerDone = true;
                    x += L"<NavigationViewItemHeader Content=\"" + Str(L"navFeatures") + L"\"/>";
                }
                if (std::wstring(p.tag) == L"about" || std::wstring(p.tag) == L"bug") continue;
                x += item(p);
            }
            // Report a bug and About sit at the bottom of the pane, as in Windows' own apps.
            x += L"</NavigationView.MenuItems><NavigationView.FooterMenuItems>";
            for (auto const& p : kPages)
                if (std::wstring(p.tag) == L"bug" || std::wstring(p.tag) == L"about") x += item(p);
            x += L"</NavigationView.FooterMenuItems>" + page + L"</NavigationView></Grid>";
            return x;
        }

        void Send(const wchar_t* scope, double id, const wchar_t* key, IJsonValue const& value)
        {
            if (g.wiring || !g.send) return;
            JsonObject o;
            o.SetNamedValue(L"scope", JsonValue::CreateStringValue(scope));
            o.SetNamedValue(L"box", JsonValue::CreateNumberValue(id));
            o.SetNamedValue(L"key", JsonValue::CreateStringValue(key));
            o.SetNamedValue(L"value", value);
            g.send(o);
        }

        // A named element by walking the tree: for cards moved in from another XAML document
        // (Refresh), whose names their new page's FindName does not know.
        mux::DependencyObject FindNamed(mux::DependencyObject const& o, const std::wstring& name)
        {
            if (auto fe = o.try_as<mux::FrameworkElement>(); fe && fe.Name() == name) return o;
            int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
            for (int i = 0; i < n; i++)
                if (auto r = FindNamed(mux::Media::VisualTreeHelper::GetChild(o, i), name)) return r;
            return nullptr;
        }

        template <class T> T Find(mux::FrameworkElement const& root, const std::wstring& name)
        {
            auto o = root.FindName(name);
            if (!o && g.moved) o = FindNamed(root, name);
            return o ? o.try_as<T>() : T{ nullptr };
        }

        std::wstring Tag(muxc::ComboBox const& c, const wchar_t* fallback)
        {
            auto it = c.SelectedItem().try_as<muxc::ComboBoxItem>();
            return it ? std::wstring(winrt::unbox_value_or<winrt::hstring>(it.Tag(), fallback).c_str()) : fallback;
        }

        void OnCombo(mux::FrameworkElement const& root, const std::wstring& name, std::function<void(std::wstring)> f)
        {
            if (auto c = Find<muxc::ComboBox>(root, name))
                c.SelectionChanged([f](auto&& sender, auto&&) { f(Tag(sender.template as<muxc::ComboBox>(), L"")); });
        }

        void OnToggle(mux::FrameworkElement const& root, const std::wstring& name, const wchar_t* scope, const wchar_t* key, double id = 0)
        {
            if (auto t = Find<muxc::ToggleSwitch>(root, name))
            {
                t.Toggled([scope, key, id](auto&& sender, auto&&)
                {
                    auto t = sender.template as<muxc::ToggleSwitch>();
                    // Its "On"/"Off" text, beside it (see Toggle). (Found again each time: a weak
                    // reference to a text nothing else holds is empty by now, and the text stayed.)
                    if (auto row = t.Parent().template try_as<muxc::StackPanel>(); row && row.Children().Size() > 0)
                        if (auto state = row.Children().GetAt(0).template try_as<muxc::TextBlock>())
                            state.Text(winrt::hstring(Str(t.IsOn() ? L"toggleOn" : L"toggleOff")));
                    Send(scope, id, key, JsonValue::CreateBooleanValue(t.IsOn()));
                });
            }
        }

        // ------------------------------------------------------------ Updates › Get beta versions
        // Turned on: a warning first (a beta will crash, the ping that comes with it, where to
        // report bugs, how to leave), its button usable only after 3 seconds. Off: at once.
        bool g_betaQuiet = false;  // (the switch set from here, not by the user)

        void SetBetaSwitch(muxc::ToggleSwitch const& t, bool on)
        {
            g_betaQuiet = true;
            t.IsOn(on);
            g_betaQuiet = false;
            // Its "On"/"Off" text, beside it (see Toggle).
            if (auto row = t.Parent().try_as<muxc::StackPanel>(); row && row.Children().Size() > 0)
                if (auto state = row.Children().GetAt(0).try_as<muxc::TextBlock>())
                    state.Text(winrt::hstring(Str(on ? L"toggleOn" : L"toggleOff")));
        }

        std::wstring BetaPara(const std::wstring& text, bool strong = false)
        {
            return L"<TextBlock TextWrapping=\"Wrap\" Text=\"" + text + L"\"" + (strong ? L" FontWeight=\"SemiBold\"" : L"") + L"/>";
        }

        void AskBeta(muxc::ToggleSwitch const& t)
        {
            SetBetaSwitch(t, false);
            muxc::ContentDialog d;
            d.XamlRoot(t.XamlRoot());
            if (auto st = mux::Application::Current().Resources().TryLookup(winrt::box_value(L"DefaultContentDialogStyle")))
                d.Style(st.as<mux::Style>());
            if (auto top = t.XamlRoot().Content().try_as<mux::FrameworkElement>()) d.RequestedTheme(top.ActualTheme());
            d.Title(winrt::box_value(winrt::hstring(Str(L"betaAskTitle"))));
            std::wstring bugs = Str(L"betaAskBugs");
            if (size_t at = bugs.find(L"{page}"); at != std::wstring::npos) bugs.replace(at, 6, Str(L"pageBug"));
            d.Content(LoadXaml(L"<StackPanel xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" Spacing=\"12\" MaxWidth=\"460\">" +
                               BetaPara(Str(L"betaAskCrash"), true) + BetaPara(Str(L"betaAskData")) +
                               L"<HyperlinkButton Padding=\"0\" Content=\"" + Str(L"betaAskPrivacy") +
                               L"\" NavigateUri=\"https://github.com/deskboxes/deskboxes/blob/main/docs/PRIVACY.md#beta-versions\"/>" +
                               BetaPara(bugs) + BetaPara(Str(L"betaAskBack")) + L"</StackPanel>"));
            d.CloseButtonText(winrt::hstring(Str(L"betaAskCancel")));
            d.DefaultButton(muxc::ContentDialogButton::Close);
            // Its button after 3 seconds, counting down on it.
            auto left = std::make_shared<int>(3);
            auto label = [left] { return winrt::hstring(Str(L"betaAskOk") + (*left > 0 ? L" (" + std::to_wstring(*left) + L")" : L"")); };
            d.PrimaryButtonText(label());
            d.IsPrimaryButtonEnabled(false);
            auto timer = d.DispatcherQueue().CreateTimer();
            timer.Interval(std::chrono::seconds(1));
            timer.IsRepeating(true);
            winrt::weak_ref<muxc::ContentDialog> wd{ d };
            timer.Tick([left, label, wd](auto const& tm, auto&&)
                {
                    auto d = wd.get();
                    if (!d) { tm.Stop(); return; }
                    if (--*left <= 0) { tm.Stop(); d.IsPrimaryButtonEnabled(true); }
                    d.PrimaryButtonText(label());
                });
            winrt::weak_ref<muxc::ToggleSwitch> wt{ t };
            d.PrimaryButtonClick([wt](auto&&, auto&&)
                {
                    if (auto t = wt.get()) SetBetaSwitch(t, true);
                    Send(L"update", 0, L"beta", JsonValue::CreateBooleanValue(true));
                });
            d.Closed([timer](auto&&, auto&&) { timer.Stop(); });
            timer.Start();
            d.ShowAsync();
        }

        void WireBeta(mux::FrameworkElement const& root)
        {
            if (auto t = Find<muxc::ToggleSwitch>(root, L"UpdateBeta"))
                t.Toggled([](auto&& sender, auto&&)
                    {
                        if (g_betaQuiet || g.wiring) return;
                        auto t = sender.template as<muxc::ToggleSwitch>();
                        if (t.IsOn())
                        {
                            if (!Guarded(L"the beta question", [&] { AskBeta(t); })) SetBetaSwitch(t, false);
                            return;
                        }
                        SetBetaSwitch(t, false);
                        Send(L"update", 0, L"beta", JsonValue::CreateBooleanValue(false));
                    });
        }

        void OnClick(mux::FrameworkElement const& root, const std::wstring& name, const wchar_t* scope, double id, const wchar_t* key)
        {
            if (auto b = Find<muxc::Button>(root, name))
                b.Click([scope, id, key](auto&&, auto&&) { Send(scope, id, key, JsonValue::CreateBooleanValue(true)); });
        }

        // A text field sends its text when it loses focus or on Enter (only if it changed).
        void OnText(mux::FrameworkElement const& root, const std::wstring& name, const wchar_t* scope, double id, const wchar_t* key)
        {
            auto t = Find<muxc::TextBox>(root, name);
            if (!t) return;
            auto orig = std::make_shared<std::wstring>(t.Text().c_str());
            auto commit = [orig, scope, id, key](muxc::TextBox const& t)
            {
                std::wstring now = t.Text().c_str();
                if (now == *orig) return;
                *orig = now;
                Send(scope, id, key, JsonValue::CreateStringValue(now));
            };
            t.LostFocus([commit](auto&& sender, auto&&) { commit(sender.template as<muxc::TextBox>()); });
            t.KeyDown([commit](auto&& sender, mux::Input::KeyRoutedEventArgs const& e) { if (e.Key() == winrt::Windows::System::VirtualKey::Enter) commit(sender.template as<muxc::TextBox>()); });
        }

        // ------------------------------------------------------------ numbers and colors
        // The sliders of the shown page (NumSlider), by name; their label and reset button follow.
        struct NumCtl { muxc::Grid row{ nullptr }; muxc::Slider slider{ nullptr }; };
        std::map<std::wstring, NumCtl> g_sliders;

        // A slider's value text ("60%", "8 px") and its reset button (shown off the default).
        void PaintNum(const std::wstring& name)
        {
            auto it = g_nums.find(name);
            auto at = g_sliders.find(name);
            if (it == g_nums.end() || at == g_sliders.end()) return;
            auto const& [row, s] = at->second;
            auto const& n = it->second;
            std::wstring text = Num(std::round(s.Value() * 100.0) / 100.0) + (n.unit == L"%" ? L"%" : L"\x00A0" + n.unit);
            if (auto t = row.Children().GetAt(1).try_as<muxc::TextBlock>()) t.Text(winrt::hstring(text));
            if (s.IsEnabled() != n.enabled) s.IsEnabled(n.enabled);
            bool off = n.enabled && std::fabs(s.Value() - n.def) > 0.001;
            if (auto b = row.Children().GetAt(0).try_as<muxc::Button>()) b.Visibility(off ? mux::Visibility::Visible : mux::Visibility::Collapsed);
        }

        void PaintNums()
        {
            for (auto const& [name, c] : g_sliders) PaintNum(name);
        }

        // `reset`: for an automatic number (one that follows another setting until it is set),
        // what makes it automatic again; without it, a reset sets the default.
        void OnSlider(mux::FrameworkElement const& root, const std::wstring& name, std::function<void(double)> f, std::function<void()> reset = nullptr)
        {
            auto s = Find<muxc::Slider>(root, name);
            if (!s) return;
            auto row = Find<muxc::Grid>(root, name + L"Row");
            if (!row || row.Children().Size() < 3) return;
            g_sliders.insert_or_assign(name, NumCtl{ row, s });
            PaintNum(name);
            s.ValueChanged([name, f](auto&&, mux::Controls::Primitives::RangeBaseValueChangedEventArgs const& e)
            {
                PaintNum(name);
                if (!g.wiring) f(e.NewValue());
            });
            auto b = row.Children().GetAt(0).as<muxc::Button>();
            b.Click([name, reset](auto&&, auto&&)
            {
                auto it = g_nums.find(name);
                auto at = g_sliders.find(name);
                if (it == g_nums.end() || at == g_sliders.end()) return;
                auto s = at->second.slider;
                // (The button goes away: the focus stays on the row.)
                s.Focus(mux::FocusState::Programmatic);
                if (!reset) { s.Value(it->second.def); return; }
                bool was = g.wiring;
                g.wiring = true;
                s.Value(it->second.def);
                g.wiring = was;
                reset();
            });
        }

        // A color field's rows and its picker's button (ColorField). `owner`: the data the color is
        // in, under `key`; `set`: sends a pick.
        using ColorOwner = std::function<JsonObject()>;
        struct ColorCtl { std::wstring name; muxc::ComboBox list{ nullptr }; muxc::Button btn{ nullptr }; muxc::Border sw{ nullptr }; ColorOwner owner; std::wstring key; std::function<void(std::wstring)> set; };
        std::vector<ColorCtl> g_colors;

        winrt::Windows::UI::Color ArgbColor(const std::wstring& hex)
        {
            uint32_t v = (uint32_t)wcstoul(hex.c_str() + 1, nullptr, 16);
            return { (uint8_t)(hex.size() > 7 ? v >> 24 : 255), (uint8_t)(v >> 16), (uint8_t)(v >> 8), (uint8_t)v };
        }

        bool IsHex(const std::wstring& c) { return c.size() == 7 && c[0] == L'#'; }

        // The frame of a preset in use.
        mux::Media::Brush AccentBrush()
        {
            auto b = mux::Application::Current().Resources().TryLookup(winrt::box_value(L"AccentFillColorDefaultBrush")).try_as<mux::Media::Brush>();
            return b ? b : mux::Media::SolidColorBrush(ArgbColor(L"#" + AccentRgb()));
        }

        void PaintColors()
        {
            for (auto const& c : g_colors)
            {
                std::wstring cur = c.owner().GetNamedString(c.key, L"").c_str();
                c.btn.Visibility(IsHex(cur) ? mux::Visibility::Visible : mux::Visibility::Collapsed);
                if (IsHex(cur)) c.sw.Background(mux::Media::SolidColorBrush(ArgbColor(cur)));
            }
        }

        // A box or a widget in the data, or a part of it ("style", a widget's "opts").
        ColorOwner ItemOwner(bool widget, double id, const wchar_t* part = nullptr)
        {
            return [widget, id, part]() -> JsonObject
            {
                auto list = widget ? g.data.GetNamedObject(L"widgets", JsonObject()).GetNamedArray(L"list", JsonArray()) : g.data.GetNamedArray(L"boxes", JsonArray());
                for (auto const& v : list)
                    if (auto o = v.GetObject(); o.GetNamedNumber(L"id", 0) == id) return part ? o.GetNamedObject(part, JsonObject()) : o;
                return JsonObject();
            };
        }

        ColorCtl const* ColorNamed(const std::wstring& name)
        {
            for (auto const& c : g_colors)
                if (c.name == name) return &c;
            return nullptr;
        }

        // A color picked: into the shown data at once (the next refresh says the same), to the core.
        void SetColor(const std::wstring& name, const std::wstring& v)
        {
            auto c = ColorNamed(name);
            if (!c || g.wiring) return;
            c->owner().SetNamedValue(c->key, JsonValue::CreateStringValue(v));
            auto set = c->set;
            set(v);
            PaintColors();
        }

        // Any color, in a picker under the field's button (made when it is asked for: a page has
        // dozens of color fields).
        void PickColor(const std::wstring& name)
        {
            auto c = ColorNamed(name);
            if (!c || !c->btn.IsLoaded() || c->btn.Visibility() != mux::Visibility::Visible) return;
            muxc::ColorPicker cp;
            cp.ColorSpectrumShape(muxc::ColorSpectrumShape::Ring);
            cp.IsAlphaEnabled(false);
            cp.IsMoreButtonVisible(false);
            cp.IsColorChannelTextInputVisible(false);
            std::wstring cur = c->owner().GetNamedString(c->key, L"").c_str();
            if (IsHex(cur)) cp.Color(ArgbColor(cur));
            cp.ColorChanged([name](auto&&, muxc::ColorChangedEventArgs const& e)
            {
                auto k = e.NewColor();
                wchar_t h[16]; swprintf_s(h, L"#%02X%02X%02X", k.R, k.G, k.B);
                SetColor(name, h);
                // (A listed color changed with the button beside it is the person's own now.)
                if (auto c = ColorNamed(name))
                {
                    int last = (int)c->list.Items().Size() - 1;
                    if (!g.wiring && c->list.SelectedIndex() != last) { g.wiring = true; c->list.SelectedIndex(last); g.wiring = false; }
                }
            });
            muxc::Flyout fl;
            fl.Placement(muxc::Primitives::FlyoutPlacementMode::Bottom);
            fl.Content(cp);
            fl.ShowAt(c->btn);
        }

        void WireColor(mux::FrameworkElement const& root, const std::wstring& name, ColorOwner owner, const std::wstring& key, std::function<void(std::wstring)> set)
        {
            auto c = Find<muxc::ComboBox>(root, name);
            auto b = Find<muxc::Button>(root, name + L"Btn");
            auto sw = Find<muxc::Border>(root, name + L"Sw");
            if (!c || !b || !sw) return;
            g_colors.push_back({ name, c, b, sw, owner, key, set });
            c.SelectionChanged([name, owner, key](auto&& sender, auto&&)
            {
                if (g.wiring) return;
                std::wstring v = Tag(sender.template as<muxc::ComboBox>(), L"");
                if (v != L"custom") { SetColor(name, v); return; }
                // Any color: from the one there was (else the accent), its picker open.
                auto o = owner();
                std::wstring was = o.GetNamedString(key, L"").c_str();
                if (was == L"same") was = o.GetNamedString(L"color", L"").c_str();
                SetColor(name, IsHex(was) ? was : L"#" + AccentRgb());
                sender.template as<muxc::ComboBox>().DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [name] { PickColor(name); });
            });
            b.Click([name](auto&&, auto&&) { PickColor(name); });
        }

        void WireStyle(mux::FrameworkElement const& root, const std::wstring& prefix, const wchar_t* scope, double id)
        {
            std::wstring sc = scope;
            WireColor(root, prefix + L"Color", sc == L"default" ? ColorOwner([] { return g.data.GetNamedObject(L"default", JsonObject()); }) : ItemOwner(sc == L"widget", id, L"style"), L"color",
                      [sc, id](std::wstring v) { Send(sc.c_str(), id, L"color", JsonValue::CreateStringValue(v)); });
            OnSlider(root, prefix + L"Opacity", [sc, id](double v) { Send(sc.c_str(), id, L"opacity", JsonValue::CreateNumberValue(1.0 - v / 100.0)); });
            OnSlider(root, prefix + L"Blur", [sc, id](double v) { Send(sc.c_str(), id, L"blur", JsonValue::CreateNumberValue(v)); });
        }

        void Build();

        // A fine-tuning change: the preset no longer matches (the next refresh says if it does).
        // ------------------------------------------------------------ Look > Selection
        bool SelIs(JsonObject const& s, JsonObject const& p)
        {
            for (const wchar_t* k : { L"color", L"hoverColor", L"outline", L"anim" })
                if (s.GetNamedString(k, L"") != p.GetNamedString(k, L"")) return false;
            for (const wchar_t* k : { L"radius", L"hover", L"strength" })
                if (std::fabs(s.GetNamedNumber(k, 0) - p.GetNamedNumber(k, 0)) > 0.005) return false;
            if (p.GetNamedString(L"outline", L"") != L"none" && std::fabs(s.GetNamedNumber(L"outlineW", 0) - p.GetNamedNumber(L"outlineW", 0)) > 0.005) return false;
            return s.GetNamedBoolean(L"drop", true) == p.GetNamedBoolean(L"drop", true) && s.GetNamedBoolean(L"brighten", true) == p.GetNamedBoolean(L"brighten", true);
        }

        // The page's elements that show the style. (Held: a weak reference to an element nothing
        // else refers to from here is empty at once. No handler of theirs holds this in turn, but
        // the sample's icons': those are not in it.)
        struct SelView
        {
            struct Item { muxc::Border hover{ nullptr }, on{ nullptr }, icon{ nullptr }; bool over = false, selected = false; };
            std::vector<Item> items;
            std::vector<std::pair<std::wstring, muxc::Button>> presets;
            muxc::Border band{ nullptr };
        };
        std::shared_ptr<SelView> g_sel;

        // `live`: after a click or the pointer (else set at once: the page is being made).
        void PaintSelItem(SelView::Item const& it, bool live = true)
        {
            auto s = SelData();
            bool anim = live && s.GetNamedString(L"anim", L"fade") != L"none" && winrt::Windows::UI::ViewManagement::UISettings().AnimationsEnabled();
            auto set = [&](muxc::Border const& b, SelMark const& m, bool on)
            {
                if (!b) return;
                b.Background(mux::Media::SolidColorBrush(ArgbColor(m.fill)));
                b.BorderBrush(mux::Media::SolidColorBrush(ArgbColor(m.line)));
                b.BorderThickness(mux::ThicknessHelper::FromUniformLength(m.width));
                b.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(m.radius));
                double to = on ? 1.0 : 0.0;
                if (b.Opacity() == to) return;
                mux::ScalarTransition t{ nullptr };
                if (anim) { t = mux::ScalarTransition(); t.Duration(std::chrono::milliseconds(on ? 120 : 200)); }
                b.OpacityTransition(t);
                b.Opacity(to);
            };
            set(it.hover, SelMarkOf(s, false, false), it.over && !it.selected);
            set(it.on, SelMarkOf(s, true, it.over), it.selected);
            if (auto ic = it.icon)
            {
                mux::Vector3Transition t{ nullptr };
                if (anim) { t = mux::Vector3Transition(); t.Duration(std::chrono::milliseconds(it.over ? 120 : 200)); }
                ic.ScaleTransition(t);
                ic.CenterPoint({ 24.0f, 24.0f, 0.0f });
                float k = it.over && s.GetNamedString(L"anim", L"") == L"grow" ? 1.07f : 1.0f;
                ic.Scale({ k, k, 1.0f });
            }
        }

        // The sample and the preset in use.
        void PaintSel()
        {
            if (!g_sel) return;
            auto s = SelData();
            for (auto const& it : g_sel->items) PaintSelItem(it, false);
            for (auto const& v : s.GetNamedArray(L"presets", JsonArray()))
            {
                auto p = v.GetObject();
                for (auto const& [id, b] : g_sel->presets)
                    if (id == p.GetNamedString(L"id", L"").c_str())
                        b.BorderBrush(SelIs(s, p) ? AccentBrush() : mux::Media::SolidColorBrush(winrt::Windows::UI::Colors::Transparent()));
            }
            // The rectangle, as `paint_band_mark` draws it.
            if (auto b = g_sel->band)
            {
                std::wstring pick = s.GetNamedString(L"bandColor", L"accent").c_str();
                std::wstring rgb = SelRgb(pick == L"same" ? std::wstring(s.GetNamedString(L"color", L"").c_str()) : pick);
                bool gray = rgb.empty(), line = s.GetNamedBoolean(L"bandLine", true);
                const wchar_t* c = gray ? L"FFFFFF" : rgb.c_str();
                b.Background(mux::Media::SolidColorBrush(ArgbColor(Argb(s.GetNamedNumber(L"bandStrength", 0.30) * (gray ? 0.5 : 1.0), c))));
                b.BorderBrush(mux::Media::SolidColorBrush(ArgbColor(Argb(gray ? 0.6 : 0.85, c))));
                b.BorderThickness(mux::ThicknessHelper::FromUniformLength(line ? 1.0 : 0.0));
                b.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(s.GetNamedNumber(L"bandRadius", 2.0)));
            }
            g_nums[L"SelOutlineW"].enabled = s.GetNamedString(L"outline", L"none") != L"none";
            PaintNum(L"SelOutlineW");
        }

        // A change made on the page: to the core, and to what the page shows.
        void SetSel(const wchar_t* key, IJsonValue const& value)
        {
            if (g.wiring) return;
            SelData().SetNamedValue(key, value);
            Send(L"select", 0, key, value);
            PaintSel();
        }

        void WireSelect(mux::FrameworkElement const& root)
        {
            g_sel = nullptr;
            if (!Find<mux::FrameworkElement>(root, L"SelSample")) return;
            g_sel = std::make_shared<SelView>();
            auto view = g_sel;
            for (int i = 0; i < 5; i++)
            {
                std::wstring n = std::to_wstring(i);
                SelView::Item it;
                it.hover = Find<muxc::Border>(root, L"SelHov" + n);
                it.on = Find<muxc::Border>(root, L"SelOn" + n);
                it.icon = Find<muxc::Border>(root, L"SelIcon" + n);
                it.selected = i == 1;
                view->items.push_back(it);
                auto item = Find<muxc::Grid>(root, L"SelItem" + n);
                if (!item) continue;
                auto over = [view, i](bool on) { view->items[i].over = on; PaintSelItem(view->items[i]); };
                item.PointerEntered([over](auto&&, auto&&) { over(true); });
                item.PointerExited([over](auto&&, auto&&) { over(false); });
                item.PointerCanceled([over](auto&&, auto&&) { over(false); });
                item.Tapped([view, i](auto&&, auto&&)
                {
                    // As on the desktop: the one clicked, or with Ctrl one more or less.
                    bool ctrl = GetKeyState(VK_CONTROL) < 0;
                    for (int k = 0; k < (int)view->items.size(); k++)
                    {
                        auto& it = view->items[k];
                        if (k == i) it.selected = ctrl ? !it.selected : true;
                        else if (!ctrl) it.selected = false;
                        PaintSelItem(it);
                    }
                });
            }
            // A click beside the icons: none selected.
            if (auto all = Find<muxc::Grid>(root, L"SelSample"))
                all.Tapped([view](auto&& sender, mux::Input::TappedRoutedEventArgs const& e)
                {
                    if (e.OriginalSource() != sender.template as<winrt::Windows::Foundation::IInspectable>()) return;
                    for (auto& it : view->items) { it.selected = false; PaintSelItem(it); }
                });
            for (auto const& v : SelData().GetNamedArray(L"presets", JsonArray()))
            {
                std::wstring id = v.GetObject().GetNamedString(L"id", L"").c_str();
                auto b = Find<muxc::Button>(root, L"SelPreset_" + id);
                if (!b) continue;
                view->presets.emplace_back(id, b);
                b.Click([id](auto&&, auto&&)
                {
                    if (g.wiring) return;
                    auto s = SelData();
                    for (auto const& v : s.GetNamedArray(L"presets", JsonArray()))
                        if (auto p = v.GetObject(); id == p.GetNamedString(L"id", L"").c_str())
                            for (auto const& kv : p)
                                if (kv.Key() != L"id") s.SetNamedValue(kv.Key(), kv.Value());
                    // (The core answers with the settings; that sets the controls.)
                    Send(L"select", 0, L"preset", JsonValue::CreateStringValue(id));
                    PaintSel();
                });
            }
            auto color = [&](const wchar_t* name, const wchar_t* key)
            {
                WireColor(root, name, SelData, key, [key](std::wstring v) { SetSel(key, JsonValue::CreateStringValue(v)); });
            };
            color(L"SelColor", L"color");
            color(L"SelHoverColor", L"hoverColor");
            color(L"SelBandColor", L"bandColor");
            view->band = Find<muxc::Border>(root, L"SelBandDemo");
            auto num = [&](const wchar_t* name, const wchar_t* key, double per)
            {
                OnSlider(root, name, [key, per](double v) { SetSel(key, JsonValue::CreateNumberValue(v / per)); });
            };
            num(L"SelStrength", L"strength", 100);
            num(L"SelHover", L"hover", 100);
            num(L"SelRadius", L"radius", 1);
            num(L"SelOutlineW", L"outlineW", 1);
            num(L"SelBandStrength", L"bandStrength", 100);
            num(L"SelBandRadius", L"bandRadius", 1);
            OnCombo(root, L"SelOutline", [](std::wstring v) { SetSel(L"outline", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"SelAnim", [](std::wstring v) { SetSel(L"anim", JsonValue::CreateStringValue(v)); });
            auto flag = [&](const wchar_t* name, const wchar_t* key)
            {
                OnToggle(root, name, L"select", key);
                if (auto t = Find<muxc::ToggleSwitch>(root, name))
                    t.Toggled([key](auto&& sender, auto&&)
                    {
                        if (g.wiring) return;
                        SelData().SetNamedValue(key, JsonValue::CreateBooleanValue(sender.template as<muxc::ToggleSwitch>().IsOn()));
                        PaintSel();
                    });
            };
            flag(L"SelBright", L"brighten");
            flag(L"SelDrop", L"drop");
            flag(L"SelBandLine", L"bandLine");
            PaintSel();
        }

        // Look's presets: the one in use has the frame (none after a change here, until the core
        // says otherwise).
        std::vector<std::pair<std::wstring, muxc::Button>> g_presets;
        void PaintPresets(bool none = false)
        {
            std::wstring cur = none ? L"" : g.data.GetNamedObject(L"look", JsonObject()).GetNamedString(L"preset", L"").c_str();
            for (auto const& [id, b] : g_presets) b.BorderBrush(id == cur ? AccentBrush() : mux::Media::SolidColorBrush(winrt::Windows::UI::Colors::Transparent()));
        }

        void SwitchPage();

        // The page left for another one, kept for going back (a new visit ends the way forward).
        void NoteVisit(const std::wstring& to)
        {
            if (to == g.page || g.historyMove) return;
            g.back.push_back(g.page);
            if (g.back.size() > 50) g.back.erase(g.back.begin());
            g.forward.clear();
        }

        // Open a page from inside a page (a Home tile): select its navigation entry, which
        // switches the page; an entry under the closed Look group: build the window anew.
        void GoTo(const std::wstring& tag)
        {
            NoteVisit(tag);
            g.page = tag;
            auto root = g.window ? g.window.Content().try_as<mux::FrameworkElement>() : mux::FrameworkElement{ nullptr };
            auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr };
            if (nav)
                for (auto const& o : nav.MenuItems())
                    if (auto it = o.try_as<muxc::NavigationViewItem>())
                        if (winrt::unbox_value_or<winrt::hstring>(it.Tag(), L"") == tag)
                        {
                            // (An entry under Look stayed marked as selected beside the new one.)
                            for (auto const& p : nav.MenuItems())
                                if (auto grp = p.try_as<muxc::NavigationViewItem>())
                                    for (auto const& c : grp.MenuItems())
                                        if (auto ci = c.try_as<muxc::NavigationViewItem>()) ci.IsSelected(false);
                            nav.SelectedItem(it);
                            return;
                        }
            for (auto const& p : kPages)
                if (tag == p.tag && p.group) g.lookOpen = true;
            if (g.window) g.window.DispatcherQueue().TryEnqueue([] { Guarded(L"a page", [] { Build(); }); });
        }

        // Back to the page before (or forward again): the page is opened as its navigation
        // entry would open it, without being noted as a new visit.
        void MoveInHistory(bool backward)
        {
            auto& from = backward ? g.back : g.forward;
            auto& to = backward ? g.forward : g.back;
            if (from.empty() || !g.window) return;
            std::wstring tag = from.back();
            from.pop_back();
            to.push_back(g.page);
            g.historyMove = true;
            GoTo(tag);
            g.historyMove = false;
        }

        // The mouse's back and forward buttons anywhere in the window (also over controls that
        // handle the press themselves), Alt+Left / Alt+Right and the keyboard's Back key.
        void WireHistory(mux::FrameworkElement const& root)
        {
            root.AddHandler(mux::UIElement::PointerPressedEvent(), winrt::box_value(mux::Input::PointerEventHandler(
                [root = winrt::make_weak(root)](auto&&, mux::Input::PointerRoutedEventArgs const& e)
                {
                    auto r = root.get();
                    if (!r) return;
                    auto p = e.GetCurrentPoint(r).Properties();
                    if (p.IsXButton1Pressed()) { e.Handled(true); MoveInHistory(true); }
                    else if (p.IsXButton2Pressed()) { e.Handled(true); MoveInHistory(false); }
                })), true);
            using winrt::Windows::System::VirtualKey;
            using winrt::Windows::System::VirtualKeyModifiers;
            auto key = [&](VirtualKey k, VirtualKeyModifiers m, bool backward)
            {
                mux::Input::KeyboardAccelerator a;
                a.Key(k);
                a.Modifiers(m);
                a.Invoked([backward](auto&&, mux::Input::KeyboardAcceleratorInvokedEventArgs const& e) { e.Handled(true); MoveInHistory(backward); });
                root.KeyboardAccelerators().Append(a);
            };
            root.KeyboardAcceleratorPlacementMode(mux::Input::KeyboardAcceleratorPlacementMode::Hidden);
            key(VirtualKey::Left, VirtualKeyModifiers::Menu, true);
            key(VirtualKey::Right, VirtualKeyModifiers::Menu, false);
            key(VirtualKey::GoBack, VirtualKeyModifiers::None, true);
            key(VirtualKey::GoForward, VirtualKeyModifiers::None, false);
        }

        // ------------------------------------------------------------ finding a setting

        std::wstring Lower(std::wstring s)
        {
            if (!s.empty()) CharLowerBuffW(s.data(), (DWORD)s.size());
            return s;
        }

        const wchar_t* PageTitleKey(const std::wstring& tag)
        {
            for (auto const& p : kPages)
                if (tag == p.tag) return p.title;
            return L"";
        }

        // Every page's cards and headings (Home's tiles only lead to pages: left out).
        void BuildIndex()
        {
            g.index.clear();
            g.indexing = true;
            for (auto const& p : kPages)
            {
                if (std::wstring(p.tag) == L"home") continue;
                g.indexPage = p.tag;
                g.index.push_back({ p.tag, Unesc(Str(p.title)), L"", true });
                // (The settings of one page are not found, then; the others' are.)
                Guarded(p.tag, [&] { p.build(); });
            }
            g.indexing = false;
        }

        // What a suggestion says: the setting, and its page after it.
        std::wstring Label(const State::Entry& e)
        {
            return e.isPage ? e.title : e.title + L"  ·  " + Unesc(Str(PageTitleKey(e.page)));
        }

        // Settings whose words have all of the query's words in them (names first, then pages,
        // then descriptions), at most 12, each once.
        std::vector<State::Entry> Search(const std::wstring& query)
        {
            std::vector<std::wstring> words;
            {
                std::wstring q = Lower(query), w;
                for (wchar_t c : q + L" ")
                    if (iswspace(c)) { if (!w.empty()) words.push_back(w); w.clear(); }
                    else w += c;
            }
            std::vector<State::Entry> out;
            if (words.empty()) return out;
            if (g.index.empty()) BuildIndex();
            std::vector<std::pair<int, size_t>> ranked;
            for (size_t i = 0; i < g.index.size(); i++)
            {
                auto const& e = g.index[i];
                std::wstring title = Lower(e.title), all = title + L" " + Lower(e.desc) + L" " + Lower(Unesc(Str(PageTitleKey(e.page))));
                bool every = std::all_of(words.begin(), words.end(), [&](auto const& w) { return all.find(w) != std::wstring::npos; });
                if (!every) continue;
                bool inTitle = std::all_of(words.begin(), words.end(), [&](auto const& w) { return title.find(w) != std::wstring::npos; });
                int rank = title.rfind(words[0], 0) == 0 ? 0 : inTitle ? 1 : e.isPage ? 2 : 3;
                ranked.push_back({ rank, i });
            }
            std::stable_sort(ranked.begin(), ranked.end(), [](auto const& a, auto const& b) { return a.first < b.first; });
            std::set<std::wstring> seen;
            for (auto const& [rank, i] : ranked)
            {
                auto const& e = g.index[i];
                if (e.title.empty() || !seen.insert(e.page + L"|" + e.title).second) continue;
                out.push_back(e);
                if (out.size() == 12) break;
            }
            return out;
        }

        muxc::TextBlock FindText(mux::DependencyObject const& o, const std::wstring& text)
        {
            if (auto t = o.try_as<muxc::TextBlock>(); t && t.Text() == text) return t;
            int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
            for (int i = 0; i < n; i++)
                if (auto t = FindText(mux::Media::VisualTreeHelper::GetChild(o, i), text)) return t;
            return nullptr;
        }

        // A card outlined for a moment gets its own border back.
        void EndFlash()
        {
            if (g.flashTimer) g.flashTimer.Stop();
            auto end = std::exchange(g.flashEnd, nullptr);
            if (end) Guarded(L"a card's border", end);
        }

        // The card being looked for, once its page is there: brought into view and outlined in
        // the accent color for a moment. False while the page is not there yet.
        bool ShowFound()
        {
            if (g.findTitle.empty()) return true;
            if (!g.window || g.builtPage != g.page) return false;
            auto root = g.window.Content().try_as<mux::FrameworkElement>();
            auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr };
            auto page = nav ? nav.Content().try_as<mux::FrameworkElement>() : mux::FrameworkElement{ nullptr };
            auto body = page ? Find<mux::FrameworkElement>(page, L"PageBody") : mux::FrameworkElement{ nullptr };
            auto text = body ? FindText(body, g.findTitle) : muxc::TextBlock{ nullptr };
            if (!text) return false;
            g.findTitle.clear();
            // Its card: the Border around it (a heading has none).
            muxc::Border card{ nullptr };
            for (mux::DependencyObject o = mux::Media::VisualTreeHelper::GetParent(text); o && o != body; o = mux::Media::VisualTreeHelper::GetParent(o))
                if ((card = o.try_as<muxc::Border>())) break;
            mux::UIElement target = card ? card.as<mux::UIElement>() : text.as<mux::UIElement>();
            mux::BringIntoViewOptions opt;
            opt.AnimationDesired(true);
            opt.VerticalAlignmentRatio(0.3);
            target.StartBringIntoView(opt);
            if (card)
            {
                auto accent = winrt::Windows::UI::ViewManagement::UISettings().GetColorValue(winrt::Windows::UI::ViewManagement::UIColorType::Accent);
                // (One outlined just before gets its own border back first: this may be it.)
                EndFlash();
                g.flashEnd = [weak = winrt::weak_ref<muxc::Border>(card), brush = card.BorderBrush(), thick = card.BorderThickness()]
                {
                    if (auto c = weak.get()) { c.BorderBrush(brush); c.BorderThickness(thick); }
                };
                g.flashTimer = g.window.DispatcherQueue().CreateTimer();
                g.flashTimer.Interval(std::chrono::milliseconds(1800));
                g.flashTimer.IsRepeating(false);
                g.flashTimer.Tick([](auto&&, auto&&) { EndFlash(); });
                card.BorderBrush(mux::Media::SolidColorBrush(accent));
                card.BorderThickness(mux::ThicknessHelper::FromUniformLength(2));
                g.flashTimer.Start();
            }
            return true;
        }

        // A suggestion chosen: its page, then its card.
        void OpenFound(const State::Entry& e)
        {
            Log(L"settings: found '%s' on %s", e.title.c_str(), e.page.c_str());
            g.findTitle = e.isPage ? L"" : e.title;
            g.findTries = 0;
            if (e.page != g.builtPage) GoTo(e.page);
            if (g.findTitle.empty() || ShowFound()) return;
            if (!g.findTimer)
            {
                g.findTimer = g.window.DispatcherQueue().CreateTimer();
                g.findTimer.Interval(std::chrono::milliseconds(80));
                g.findTimer.Tick([](auto&&, auto&&)
                {
                    // (The page fades in over a moment; given up after a few seconds.)
                    bool found = false;
                    Guarded(L"finding a card", [&] { found = ShowFound(); });
                    if (found || ++g.findTries > 50) { g.findTimer.Stop(); g.findTitle.clear(); }
                });
            }
            g.findTimer.Start();
        }

        void WireFind(mux::FrameworkElement const& root)
        {
            auto f = Find<muxc::AutoSuggestBox>(root, L"Find");
            if (!f) return;
            f.TextChanged([](muxc::AutoSuggestBox const& s, muxc::AutoSuggestBoxTextChangedEventArgs const& e)
            {
                if (e.Reason() != muxc::AutoSuggestionBoxTextChangeReason::UserInput) return;
                g.hits = Search(s.Text().c_str());
                auto items = winrt::single_threaded_vector<winrt::Windows::Foundation::IInspectable>();
                for (auto const& h : g.hits) items.Append(winrt::box_value(winrt::hstring(Label(h))));
                if (g.hits.empty() && !s.Text().empty()) items.Append(winrt::box_value(winrt::hstring(Unesc(Str(L"findNone")))));
                s.ItemsSource(items);
            });
            f.QuerySubmitted([](muxc::AutoSuggestBox const& s, muxc::AutoSuggestBoxQuerySubmittedEventArgs const& e)
            {
                int pick = g.hits.empty() ? -1 : 0;
                if (auto c = e.ChosenSuggestion())
                {
                    std::wstring t = winrt::unbox_value_or<winrt::hstring>(c, L"").c_str();
                    pick = -1;
                    for (size_t i = 0; i < g.hits.size(); i++)
                        if (Label(g.hits[i]) == t) pick = (int)i;
                }
                if (pick < 0) return;
                auto hit = g.hits[pick];
                s.Text(L"");
                s.ItemsSource(nullptr);
                OpenFound(hit);
            });
            // Going through the suggestions with the arrow keys puts the setting's name in the box.
            f.SuggestionChosen([](muxc::AutoSuggestBox const& s, muxc::AutoSuggestBoxSuggestionChosenEventArgs const& e)
            {
                std::wstring t = winrt::unbox_value_or<winrt::hstring>(e.SelectedItem(), L"").c_str();
                for (auto const& h : g.hits)
                    if (Label(h) == t) { s.Text(winrt::hstring(h.title)); return; }
            });
        }

        // A clip's file as a file:/// URI, anything but letters, digits and -._~: escaped (a space
        // in the user's name).
        std::wstring FileUri(const std::wstring& file)
        {
            std::wstring u = L"file:///";
            for (wchar_t ch : file)
            {
                if (ch == L'\\') u += L'/';
                else if ((ch < 128 && iswalnum(ch)) || wcschr(L"-._~:", ch)) u += ch;
                else
                {
                    char utf8[8]{};
                    int n = WideCharToMultiByte(CP_UTF8, 0, &ch, 1, utf8, sizeof utf8, nullptr, nullptr);
                    for (int i = 0; i < n; i++) { wchar_t h[4]; swprintf_s(h, L"%%%02X", (unsigned char)utf8[i]); u += h; }
                }
            }
            return u;
        }

        // The feature clips. A player's own video element drew its video in a way of its own
        // (softer than the picture over it, half a pixel off, and a first play off its place
        // until half a second in), so the switch from picture to video showed. So the player
        // only decodes (a frame server), each frame is copied out at the clip's own size and
        // shown as an image in the same kind of brush as the picture, which is loaded at its
        // own size too (DecodePixelWidth in Pic): both are scaled the same way, and the picture,
        // which is the clip's first frame (tools/art/export.py), and that frame look the same.

        // (From windows.graphics.directx.direct3d11.interop.h, whose ABI namespace Windows clashes
        // with winrt's in this project's other files.)
        extern "C" HRESULT __stdcall CreateDirect3D11SurfaceFromDXGISurface(IDXGISurface* dgxiSurface, void** graphicsSurface);

        // The device the frames are copied on (one for all clips; the players use it from their
        // own threads); another once it is gone (a graphics driver updated or reset).
        winrt::com_ptr<ID3D11Device> ClipDevice()
        {
            static std::mutex lock;
            static winrt::com_ptr<ID3D11Device> dev;
            std::lock_guard<std::mutex> l(lock);
            if (dev && FAILED(dev->GetDeviceRemovedReason()))
            {
                Log(L"settings: the clips' graphics device is gone (0x%08X); another is made", (unsigned)dev->GetDeviceRemovedReason());
                dev = nullptr;
            }
            for (auto type : { D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP })
            {
                if (dev) break;
                if (SUCCEEDED(D3D11CreateDevice(nullptr, type, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, nullptr, 0, D3D11_SDK_VERSION, dev.put(), nullptr, nullptr)))
                    if (auto mt = dev.try_as<ID3D10Multithread>()) mt->SetMultithreadProtected(TRUE);
            }
            return dev;
        }

        // A surface of the clip's size that a frame is copied to.
        winrt::Windows::Graphics::DirectX::Direct3D11::IDirect3DSurface ClipSurface(winrt::com_ptr<ID3D11Device> const& dev, UINT w, UINT h)
        {
            if (!dev || !w || !h) return nullptr;
            D3D11_TEXTURE2D_DESC d{};
            d.Width = w;
            d.Height = h;
            d.MipLevels = 1;
            d.ArraySize = 1;
            d.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
            d.SampleDesc.Count = 1;
            d.Usage = D3D11_USAGE_DEFAULT;
            d.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
            winrt::com_ptr<ID3D11Texture2D> tex;
            if (FAILED(dev->CreateTexture2D(&d, nullptr, tex.put()))) return nullptr;
            winrt::Windows::Graphics::DirectX::Direct3D11::IDirect3DSurface s{ nullptr };
            if (FAILED(CreateDirect3D11SurfaceFromDXGISurface(tex.as<IDXGISurface>().get(), winrt::put_abi(s)))) return nullptr;
            return s;
        }

        // A clip on its element (Clip_KEY in Pic: a Border whose ImageBrush shows the frames) and
        // the picture over it (Still_KEY), which fades once the clip shows its first frame and
        // comes back when it stops. Polled, as a frame shows apart from the player's state. The
        // timer is kept here: a timer nothing holds is released at once and never ticks.
        // What the player's own threads use of a clip. (Nothing of XAML: the last to let go of it
        // may be one of them, and XAML's objects belong to the window's thread.)
        struct ClipFrames
        {
            std::mutex lock;                                   // of the surface, its size and device
            winrt::Windows::Graphics::DirectX::Direct3D11::IDirect3DSurface surface{ nullptr };
            winrt::com_ptr<ID3D11Device> dev;
            UINT w = 0, h = 0;                                 // known once the clip is open
            winrt::Microsoft::UI::Dispatching::DispatcherQueue queue{ nullptr };
            // A frame being copied, and which play (`play`, counted up by each start) the frame on
            // show is from.
            std::atomic<bool> busy{ false };
            std::atomic<int> play{ 0 };
            std::atomic<int> shownPlay{ -1 };
            std::atomic<bool> told{ false };                   // that a frame could not be shown

            // The surface for a clip of the size known, made (anew when its device is gone).
            bool Surface()
            {
                std::lock_guard<std::mutex> l(lock);
                if (!w || !h) return true;
                if (surface && SUCCEEDED(dev->GetDeviceRemovedReason())) return true;
                surface = nullptr;
                dev = ClipDevice();
                surface = ClipSurface(dev, w, h);
                return surface != nullptr;
            }

            void Trouble(winrt::hresult_error const& e)
            {
                if (!told.exchange(true)) Log(L"settings: a clip's frame could not be shown: 0x%08X %s", (unsigned)e.code().value, e.message().c_str());
            }
        };

        // The thread the players are made and ended on. One that was playing takes 0.3 s to end
        // (on the dev PC), and a new one waits for it: on the window's thread each page with a
        // clip that was left held up the one coming in for as long. (One thread, with a message
        // loop, for all: each player made on a pool's thread left a window behind.)
        bool OnClipThread(std::function<void()> work)
        {
            static winrt::Microsoft::UI::Dispatching::DispatcherQueueController thread{ nullptr };
            return Guarded(L"a clip", [&]
                {
                    if (!thread) thread = winrt::Microsoft::UI::Dispatching::DispatcherQueueController::CreateOnDedicatedThread();
                    thread.DispatcherQueue().TryEnqueue([work] { Guarded(L"a clip", work); });
                });
        }

        void CloseClip(winrt::Windows::Media::Playback::MediaPlayer const& mp)
        {
            if (!mp) return;
            OnClipThread([mp]
                {
                    mp.Source(nullptr);
                    mp.Close();
                });
        }

        struct ClipState
        {
            bool want = false;
            bool loading = false;                              // its player is being made
            int ticks = 0;
            int shownAt = -1;                                  // the tick the video showed, -1 before
            winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer timer{ nullptr };
            winrt::weak_ref<mux::UIElement> still;
            winrt::weak_ref<mux::UIElement> player;
            winrt::Windows::Media::Playback::MediaPlayer mp{ nullptr };
            winrt::event_token opened{}, frame{}, failed{};
            mux::Media::Imaging::SoftwareBitmapSource frames{ nullptr };
            std::shared_ptr<ClipFrames> fr = std::make_shared<ClipFrames>();

            void Cover(bool on)
            {
                if (auto s = still.get()) s.Opacity(on ? 1.0 : 0.0);
            }

            void Stop()
            {
                want = false;
                Guarded(L"stopping a clip", [&]
                    {
                        Cover(true);
                        if (timer) timer.Stop();
                        if (mp) mp.Pause();
                    });
            }

            // Stopped, and its player, its file and its threads let go of.
            void Release()
            {
                Stop();
                if (mp)
                    Guarded(L"closing a clip", [&]
                        {
                            mp.VideoFrameAvailable(frame);
                            mp.MediaOpened(opened);
                            mp.MediaFailed(failed);
                        });
                CloseClip(mp);
                loading = false;
                mp = nullptr;
                frames = nullptr;
                // (A frame still on its way keeps its own.)
                auto next = std::make_shared<ClipFrames>();
                next->play = fr->play.load();
                fr = std::move(next);
            }
        };

        // The clips with a player, the one used last at the end. A player holds its file decoded
        // and some ten threads: with one kept for each tile the pointer had been over, the window
        // grew by some 5 MB and 2 threads a tile. The last few are kept.
        std::vector<std::weak_ptr<ClipState>> g_clips;
        constexpr size_t kClipsKept = 3;

        void ClipUsed(std::shared_ptr<ClipState> const& st)
        {
            std::erase_if(g_clips, [&](auto const& w) { auto c = w.lock(); return !c || !c->mp || c == st; });
            g_clips.push_back(st);
            for (size_t i = 0; g_clips.size() > kClipsKept && i + 1 < g_clips.size();)
            {
                auto c = g_clips[i].lock();
                if (c && c->want) { i++; continue; }
                g_clips.erase(g_clips.begin() + i);
                if (c) c->Release();
            }
        }

        // The window closed.
        void ReleaseClips()
        {
            for (auto const& w : std::exchange(g_clips, {}))
                if (auto c = w.lock()) c->Release();
        }

        // The player's frame, copied out and put on the clip's element (one at a time; a frame
        // that comes meanwhile is skipped). On one of the player's threads: `ws` is for the
        // window's alone.
        void ShowFrame(winrt::Windows::Media::Playback::MediaPlayer const& mp, std::weak_ptr<ClipFrames> wf, std::weak_ptr<ClipState> ws)
        {
            namespace wgi = winrt::Windows::Graphics::Imaging;
            using winrt::Windows::Foundation::AsyncStatus;
            auto f = wf.lock();
            if (!f || f->busy.exchange(true)) return;
            auto done = [wf] { if (auto f = wf.lock()) f->busy = false; };
            try
            {
                winrt::Windows::Graphics::DirectX::Direct3D11::IDirect3DSurface surface{ nullptr };
                {
                    std::lock_guard<std::mutex> l(f->lock);
                    surface = f->surface;
                }
                if (!surface) { done(); return; }
                int play = f->play;
                mp.CopyFrameToVideoSurface(surface);
                auto copy = wgi::SoftwareBitmap::CreateCopyFromSurfaceAsync(surface, wgi::BitmapAlphaMode::Premultiplied);
                copy.Completed([ws, wf, play, done](auto const& op, AsyncStatus status)
                    {
                        auto f = wf.lock();
                        if (!f) return;
                        try
                        {
                            if (status != AsyncStatus::Completed) throw winrt::hresult_error(op.ErrorCode());
                            auto bmp = op.GetResults();
                            bool queued = f->queue.TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [ws, wf, play, bmp, done]
                                {
                                    auto st = ws.lock();
                                    auto f = wf.lock();
                                    // (Released meanwhile, perhaps with another player since.)
                                    if (!st || !f || st->fr != f || !st->frames) { done(); return; }
                                    try
                                    {
                                        st->frames.SetBitmapAsync(bmp).Completed([wf, play, done](auto&&, AsyncStatus s)
                                            {
                                                if (auto f = wf.lock(); f && s == AsyncStatus::Completed) f->shownPlay = play;
                                                done();
                                            });
                                    }
                                    catch (winrt::hresult_error const& e) { f->Trouble(e); done(); }
                                });
                            if (!queued) done();
                        }
                        catch (winrt::hresult_error const& e) { f->Trouble(e); done(); }
                    });
            }
            catch (winrt::hresult_error const& e) { f->Trouble(e); done(); }
        }

        void RevealClip(std::shared_ptr<ClipState> st)
        {
            if (!st->timer)
            {
                st->timer = st->fr->queue.CreateTimer();
                st->timer.Interval(std::chrono::milliseconds(30));
                std::weak_ptr<ClipState> ws = st;
                st->timer.Tick([ws](winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer const& t, auto&&)
                    {
                        auto st = ws.lock();
                        // (Up to ~30 s: a first clip can be slow to open on a slow PC.)
                        if (!st || !st->want || ++st->ticks > 1000) { t.Stop(); return; }
                        // A frame of this play is on the element (under the picture): the
                        // picture fades a moment later.
                        if (st->shownAt < 0)
                        {
                            if (st->fr->shownPlay == st->fr->play)
                            {
                                if (auto p = st->player.get()) p.Opacity(1.0);
                                st->shownAt = st->ticks;
                                if (Timing()) Log(L"settings timing: clip's first frame at tick %d", st->ticks);
                            }
                        }
                        else if (st->ticks - st->shownAt >= 2)
                        {
                            st->Cover(false);
                            t.Stop();
                        }
                    });
            }
            st->ticks = 0;
            st->shownAt = -1;
            st->timer.Stop();
            st->timer.Start();
        }

        // Its player (from the beginning, if it played before).
        void PlayClip(const std::wstring& clip, std::shared_ptr<ClipState> st)
        {
            ClipUsed(st);
            Guarded(clip.c_str(), [&]
                {
                    ++st->fr->play;
                    // (Its graphics device may have gone since the last play.)
                    if (!st->fr->Surface()) Log(L"settings: clip %s: no surface", clip.c_str());
                    auto s = st->mp.PlaybackSession();
                    if (s.Position() > std::chrono::milliseconds(0))
                        s.Position(std::chrono::seconds(0));
                    st->mp.Play();
                    RevealClip(st);
                });
        }

        // The clip's player is made (paused, at the start), and played if it is still wanted.
        void LoadClip(mux::FrameworkElement const& e, const std::wstring& clip, std::shared_ptr<ClipState> st)
        {
            namespace wmp = winrt::Windows::Media::Playback;
            std::wstring file = ExeDir() + L"\\settings\\" + clip + (e.ActualTheme() == mux::ElementTheme::Light ? L"_l" : L"") + L".mp4";
            if (GetFileAttributesW(file.c_str()) == INVALID_FILE_ATTRIBUTES) return;
            auto brush = e.try_as<muxc::Border>() ? e.as<muxc::Border>().Background().try_as<mux::Media::ImageBrush>() : nullptr;
            if (!brush) return;
            st->fr->queue = e.DispatcherQueue();
            st->frames = mux::Media::Imaging::SoftwareBitmapSource();
            brush.ImageSource(st->frames);
            std::weak_ptr<ClipState> ws = st;
            std::weak_ptr<ClipFrames> wf = st->fr;
            auto make = [ws, wf, clip, file, queue = st->fr->queue]
            {
                wmp::MediaPlayer mp{ nullptr };
                winrt::event_token opened{}, frame{}, failed{};
                bool made = Guarded(clip.c_str(), [&]
                    {
                        mp = wmp::MediaPlayer();
                        mp.CommandManager().IsEnabled(false);
                        mp.IsMuted(true);
                        mp.IsLoopingEnabled(true);
                        mp.AutoPlay(false);
                        mp.IsVideoFrameServerEnabled(true);
                        failed = mp.MediaFailed([clip](auto&&, wmp::MediaPlayerFailedEventArgs const& f)
                            { Log(L"settings: clip %s failed (%d, 0x%08X): %s", clip.c_str(), (int)f.Error(), (unsigned)f.ExtendedErrorCode().value, f.ErrorMessage().c_str()); });
                        opened = mp.MediaOpened([wf, clip](wmp::MediaPlayer const& m, auto&&)
                            {
                                auto f = wf.lock();
                                if (!f) return;
                                Guarded(clip.c_str(), [&]
                                    {
                                        auto s = m.PlaybackSession();
                                        {
                                            std::lock_guard<std::mutex> l(f->lock);
                                            f->w = s.NaturalVideoWidth();
                                            f->h = s.NaturalVideoHeight();
                                        }
                                        if (!f->Surface()) Log(L"settings: clip %s: no surface for %ux%u", clip.c_str(), f->w, f->h);
                                    });
                            });
                        frame = mp.VideoFrameAvailable([wf, ws](wmp::MediaPlayer const& m, auto&&) { ShowFrame(m, wf, ws); });
                        mp.Source(winrt::Windows::Media::Core::MediaSource::CreateFromUri(winrt::Windows::Foundation::Uri(FileUri(file))));
                    });
                if (!made) { CloseClip(mp); mp = nullptr; }
                bool queued = queue.TryEnqueue([=]
                    {
                        auto st = ws.lock();
                        // (Not wanted any more: released meanwhile.)
                        if (!st || st->fr != wf.lock()) return CloseClip(mp);
                        st->loading = false;
                        st->mp = mp;
                        st->opened = opened;
                        st->frame = frame;
                        st->failed = failed;
                        if (mp && st->want && g.window) PlayClip(clip, st);
                    });
                if (!queued) CloseClip(mp);
            };
            st->loading = OnClipThread(make);
        }

        // Start (or restart from the beginning) a feature's clip on its element; see WireClip.
        void StartClip(mux::FrameworkElement const& e, const std::wstring& clip, std::shared_ptr<ClipState> st)
        {
            // (Its page can come in once more as the window closes.)
            if (!g.window) return;
            if (!winrt::Windows::UI::ViewManagement::UISettings().AnimationsEnabled())
            {
                static bool told = false;
                if (!told) Log(L"settings: Windows' animation effects are off: feature clips stay still");
                told = true;
                return;
            }
            st->want = true;
            st->Cover(true);
            if (st->mp) PlayClip(clip, st);
            else if (!st->loading) Guarded(clip.c_str(), [&] { LoadClip(e, clip, st); });
        }

        // A feature's clip (see Pic), muted and looping under the picture, which is its first
        // frame. On a tile it plays while the pointer is on `hover` and goes when it leaves; at
        // the top of a feature's own page (`autoplay`) it plays from the start for as long as the
        // page shows. Nothing plays when Windows' animation effects are off. The player is kept
        // out of the system's media controls.
        void WireClip(mux::FrameworkElement const& root, mux::FrameworkElement const& hover, mux::FrameworkElement const& el, bool autoplay = false,
                      muxc::Control const& focus = nullptr)
        {
            if (!hover || !el) return;
            std::wstring clip = winrt::unbox_value_or<winrt::hstring>(el.Tag(), L"").c_str();
            if (clip.empty()) return;
            winrt::weak_ref<mux::FrameworkElement> weak = el;
            // Looked up from the page: the player element's own FindName searched its template
            // and found nothing, so no clip was ever wired (0.1.5 and before).
            auto still = Find<mux::UIElement>(root, L"Still_" + std::wstring(el.Name()).substr(5));
            if (!still) return;
            mux::ScalarTransition fade;
            fade.Duration(std::chrono::milliseconds(autoplay ? 260 : 160));
            still.OpacityTransition(fade);
            auto st = std::make_shared<ClipState>();
            st->still = still;
            st->player = el;
            auto stop = [st] { st->Stop(); };
            // Home can show many tiles. Open each video on first hover so opening Settings
            // and scrolling its first screen don't have to wait for all the media players.
            if (autoplay)
                el.Loaded([weak, clip, st](auto&&, auto&&)
                    {
                        if (auto e = weak.get()) StartClip(e, clip, st);
                    });
            // The page went (another one was picked, or the window closed): the player goes too.
            el.Unloaded([st](auto&&, auto&&) { st->Release(); });
            if (autoplay) return;
            // The tile's button marks pointer events handled, so these listen to handled ones too.
            auto play = [weak, clip, st](winrt::Windows::Foundation::IInspectable const&, mux::Input::PointerRoutedEventArgs const&)
                {
                    if (auto e = weak.get()) StartClip(e, clip, st);
                };
            hover.AddHandler(mux::UIElement::PointerEnteredEvent(), winrt::box_value(mux::Input::PointerEventHandler(play)), true);
            auto leave = [stop](winrt::Windows::Foundation::IInspectable const&, mux::Input::PointerRoutedEventArgs const&) { stop(); };
            for (auto ev : { mux::UIElement::PointerExitedEvent(), mux::UIElement::PointerCanceledEvent(), mux::UIElement::PointerCaptureLostEvent() })
                hover.AddHandler(ev, winrt::box_value(mux::Input::PointerEventHandler(leave)), true);
            // Reached with Tab or the arrows: it plays as under the pointer.
            if (focus)
            {
                focus.GotFocus([weak, clip, st](auto&& sender, auto&&)
                    {
                        if (sender.template as<muxc::Control>().FocusState() != mux::FocusState::Keyboard) return;
                        if (auto e = weak.get()) StartClip(e, clip, st);
                    });
                focus.LostFocus([stop](auto&&, auto&&) { stop(); });
            }
        }

        // Home's map and counts: the wallpaper under the map (read here, off the markup, at about
        // the size it shows at), a box opens its group on the Boxes page, a count its page.
        void WireHome(mux::FrameworkElement const& root)
        {
            if (auto wall = Find<muxc::Border>(root, L"MapWall"))
            {
                std::wstring tag = winrt::unbox_value_or<winrt::hstring>(wall.Tag(), L"").c_str();
                size_t bar = tag.rfind(L'|');
                std::wstring path = bar == std::wstring::npos ? tag : tag.substr(0, bar);
                int pos = bar == std::wstring::npos ? 4 : _wtoi(tag.c_str() + bar + 1);
                if (path.empty() || GetFileAttributesW(path.c_str()) == INVALID_FILE_ATTRIBUTES)
                    Log(L"settings: no wallpaper for the map ('%s')", path.c_str());
                if (!path.empty() && GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES)
                    try
                    {
                        mux::Media::Imaging::BitmapImage bmp;
                        bmp.DecodePixelWidth(720);
                        // Over the wallpaper's color, fading in once decoded (not popping in).
                        mux::ScalarTransition fade;
                        fade.Duration(std::chrono::milliseconds(220));
                        wall.Opacity(0.0);
                        wall.OpacityTransition(fade);
                        bmp.ImageOpened([w = winrt::make_weak(wall)](auto&&, auto&&)
                            {
                                if (auto e = w.get()) e.Opacity(1.0);
                            });
                        bmp.ImageFailed([path](auto&&, mux::ExceptionRoutedEventArgs const& e)
                            {
                                Log(L"settings: wallpaper for the map: %s: %s", path.c_str(), e.ErrorMessage().c_str());
                            });
                        bmp.UriSource(winrt::Windows::Foundation::Uri(FileUri(path)));
                        mux::Media::ImageBrush brush;
                        brush.ImageSource(bmp);
                        // Stretch, fit, else as fill (centered and tiled pictures: near enough).
                        brush.Stretch(pos == 2 ? mux::Media::Stretch::Fill : pos == 3 ? mux::Media::Stretch::Uniform : mux::Media::Stretch::UniformToFill);
                        wall.Background(brush);
                    }
                    catch (winrt::hresult_error const& e) { Log(L"settings: wallpaper for the map: %s", e.message().c_str()); }
            }
            for (auto const& v : g.data.GetNamedArray(L"boxes", JsonArray()))
            {
                long long id = (long long)v.GetObject().GetNamedNumber(L"id", 0);
                if (auto b = Find<muxc::Button>(root, L"MapBox_" + std::to_wstring(id)))
                    b.Click([id](auto&&, auto&&)
                        {
                            g.focusExp = L"Box" + std::to_wstring(id) + L"Exp";
                            g.expanded.insert(id);
                            GoTo(L"boxes");
                        });
            }
            for (const wchar_t* tag : { L"boxes", L"pages", L"rules" })
                if (auto b = Find<muxc::Button>(root, L"Stat_" + std::wstring(tag)))
                    b.Click([t = std::wstring(tag)](auto&&, auto&&) { GoTo(t); });
        }

        // Home's feature tiles and shortcuts are laid out once the first frame is drawn: they are
        // below the fold at the window's usual size (and come a frame later where they are not),
        // so the window shows sooner. Only for a page shown from the top.
        void DeferLater(mux::FrameworkElement const& root)
        {
            if (g.page != L"home" || !root) return;
            auto later = std::make_shared<std::vector<winrt::weak_ref<mux::UIElement>>>();
            for (auto const& t : kTiles)
                if (auto e = Find<mux::UIElement>(root, L"TileG_" + std::wstring(t.page)))
                    {
                        e.Visibility(mux::Visibility::Collapsed);
                        later->push_back(e);
                    }
            if (auto e = Find<mux::UIElement>(root, L"HomeMore"))
            {
                e.Visibility(mux::Visibility::Collapsed);
                later->push_back(e);
            }
            if (later->empty()) return;
            root.Loaded([later](auto&&, auto&&)
                {
                    auto token = std::make_shared<winrt::event_token>();
                    *token = mux::Media::CompositionTarget::Rendered([later, token](auto&&, auto&&)
                        {
                            mux::Media::CompositionTarget::Rendered(*token);
                            for (auto& w : *later)
                                if (auto e = w.get()) e.Visibility(mux::Visibility::Visible);
                        });
                });
        }

        // A place search: the words are sent once typing pauses; the core answers with the places
        // it found (ShowPlaces), and the one picked goes back by its number in that list.
        void WirePlace(mux::FrameworkElement const& root, const std::wstring& p, double id)
        {
            auto box = Find<muxc::AutoSuggestBox>(root, p + L"Place");
            if (!box) return;
            box.TextChanged([id](muxc::AutoSuggestBox const& s, muxc::AutoSuggestBoxTextChangedEventArgs const& e)
            {
                if (e.Reason() != muxc::AutoSuggestionBoxTextChangeReason::UserInput) return;
                std::wstring q = s.Text().c_str();
                q.erase(0, q.find_first_not_of(L' '));
                q.erase(q.find_last_not_of(L' ') + 1);
                g.placeFor = id;
                g.placeText = q;
                g.placeList.clear();
                if (g.placeTimer) g.placeTimer.Stop();
                if (q.size() < 2) { s.ItemsSource(nullptr); return; }
                if (!g.placeTimer)
                {
                    g.placeTimer = g.window.DispatcherQueue().CreateTimer();
                    g.placeTimer.Interval(std::chrono::milliseconds(250));
                    g.placeTimer.IsRepeating(false);
                    g.placeTimer.Tick([](auto&&, auto&&) { if (g.window) Send(L"widget", g.placeFor, L"placeQuery", JsonValue::CreateStringValue(g.placeText)); });
                }
                g.placeTimer.Start();
            });
            box.QuerySubmitted([id](muxc::AutoSuggestBox const& s, muxc::AutoSuggestBoxQuerySubmittedEventArgs const& e)
            {
                if (g.placeFor != id || g.placeList.empty()) return;
                int pick = 0;
                if (auto c = e.ChosenSuggestion())
                {
                    std::wstring t = winrt::unbox_value_or<winrt::hstring>(c, L"").c_str();
                    pick = -1;
                    for (size_t i = 0; i < g.placeList.size(); i++)
                        if (g.placeList[i] == t) { pick = (int)i; break; }
                }
                if (pick < 0) return;
                Send(L"widget", id, L"place", JsonValue::CreateNumberValue(pick));
                g.placeList.clear();
                s.ItemsSource(nullptr);
                s.Text(L"");
            });
        }

        // "2026-11-27" as the date picker's value (at noon there, clear of a clock change).
        winrt::Windows::Foundation::IReference<winrt::Windows::Foundation::DateTime> PickerDate(const std::wstring& iso)
        {
            SYSTEMTIME st{};
            if (swscanf_s(iso.c_str(), L"%hu-%hu-%hu", &st.wYear, &st.wMonth, &st.wDay) != 3) return nullptr;
            st.wHour = 12;
            FILETIME local{}, utc{};
            if (!SystemTimeToFileTime(&st, &local) || !LocalFileTimeToFileTime(&local, &utc)) return nullptr;
            auto dt = winrt::clock::from_file_time(winrt::file_time{ ((uint64_t)utc.dwHighDateTime << 32) | utc.dwLowDateTime });
            return winrt::box_value(dt).as<winrt::Windows::Foundation::IReference<winrt::Windows::Foundation::DateTime>>();
        }

        // Widgets: the add buttons, each widget's options, and the calendar's holidays and events.
        void WireWidgets(mux::FrameworkElement const& root)
        {
            for (auto const& k : kWKinds)
                if (auto b = Find<muxc::Button>(root, L"WAdd_" + std::wstring(k.kind)))
                    b.Click([kind = std::wstring(k.kind)](auto&&, auto&&) { Send(L"widget", 0, L"add", JsonValue::CreateStringValue(kind)); });
            auto wd = g.data.GetNamedObject(L"widgets", JsonObject());
            for (auto const& v : wd.GetNamedArray(L"list", JsonArray()))
            {
                double id = v.GetObject().GetNamedNumber(L"id");
                std::wstring p = L"W" + std::to_wstring((long long)id);
                using P = std::pair<const wchar_t*, const wchar_t*>;
                for (auto [name, key] : { P{ L"Size", L"size" }, P{ L"Face", L"opt.face" }, P{ L"H24", L"opt.h24" }, P{ L"Weight", L"opt.weight" }, P{ L"Align", L"opt.align" },
                                          P{ L"Marks", L"opt.marks" }, P{ L"Units", L"opt.units" }, P{ L"Detail", L"opt.detail" }, P{ L"Every", L"opt.every" }, P{ L"Frame", L"opt.frame" },
                                          P{ L"Fit", L"opt.fit" }, P{ L"Transition", L"opt.transition" }, P{ L"Font", L"opt.font" }, P{ L"NoteStyle", L"opt.notestyle" }, P{ L"Paper", L"opt.paper" } })
                    OnCombo(root, p + name, [id, key = key](std::wstring v) { Send(L"widget", id, key, JsonValue::CreateStringValue(v)); });
                for (auto [name, key] : { P{ L"Text", L"opt.text" }, P{ L"Accent", L"opt.accent" }, P{ L"CpuColor", L"opt.cpucolor" }, P{ L"MemColor", L"opt.memcolor" }, P{ L"DiskColor", L"opt.diskcolor" }, P{ L"NetColor", L"opt.netcolor" } })
                    WireColor(root, p + name, ItemOwner(true, id, L"opts"), key + 4, [id, key = key](std::wstring v) { Send(L"widget", id, key, JsonValue::CreateStringValue(v)); });
                // (Automatic until set: a reset makes them so again.)
                for (auto [name, key] : { P{ L"Radius", L"opt.radius" }, P{ L"ArtRadius", L"opt.artradius" }, P{ L"FSize", L"opt.fsize" } })
                    OnSlider(root, p + name, [id, key = key](double v) { Send(L"widget", id, key, JsonValue::CreateNumberValue(v)); },
                             [id, key = key] { Send(L"widget", id, key, JsonValue::CreateStringValue(L"")); });
                for (auto [name, key] : { P{ L"Seconds", L"opt.seconds" }, P{ L"Date", L"opt.date" }, P{ L"Numbers", L"opt.numbers" }, P{ L"Weeks", L"opt.weeks" }, P{ L"Red", L"opt.red" },
                                          P{ L"Sky", L"opt.sky" }, P{ L"Shuffle", L"opt.shuffle" }, P{ L"Sub", L"opt.sub" }, P{ L"Caption", L"opt.caption" }, P{ L"Lock", L"locked" }, P{ L"Bg", L"background" },
                                          P{ L"Shadow", L"opt.shadow" }, P{ L"Anim", L"opt.anim" }, P{ L"Effects", L"opt.effects" }, P{ L"HideDone", L"opt.hidedone" },
                                          P{ L"Disk", L"opt.disk" }, P{ L"Net", L"opt.net" }, P{ L"Art", L"opt.art" }, P{ L"Progress", L"opt.progress" }, P{ L"Count", L"opt.count" }, P{ L"AppName", L"opt.appname" }, P{ L"Stamp", L"opt.stamp" } })
                    OnToggle(root, p + name, L"widget", key, id);
                OnToggle(root, p + L"Side", L"widget", L"toSidebar", id);
                OnText(root, p + L"TodoTitle", L"widget", id, L"opt.title");
                OnText(root, p + L"Symbols", L"widget", id, L"symbols");
                OnText(root, p + L"NoteTitle", L"widget", id, L"opt.title");
                OnClick(root, p + L"ClearDone", L"widget", id, L"clearDone");
                OnClick(root, p + L"Pick", L"widget", id, L"folder");
                OnClick(root, p + L"Remove", L"widget", id, L"remove");
                OnClick(root, p + L"PlaceClear", L"widget", id, L"clearPlace");
                WireStyle(root, p, L"widget", id);
                WirePlace(root, p, id);
                if (auto ex = Find<muxc::Expander>(root, p + L"Exp"))
                {
                    long long key = (long long)id;
                    ex.Expanding([key](auto&&, auto&&) { g.wexpanded.insert(key); });
                    ex.Collapsed([key](auto&&, auto&&) { g.wexpanded.erase(key); });
                }
            }
            OnCombo(root, L"CalHolidays", [](std::wstring v) { Send(L"calendar", 0, L"holidays", JsonValue::CreateStringValue(v)); });
            // The sidebar.
            OnToggle(root, L"SideOn", L"widget", L"sidebar.on");
            OnToggle(root, L"SidePinned", L"widget", L"sidebar.pinned");
            OnCombo(root, L"SideOpen", [](std::wstring v) { Send(L"widget", 0, L"sidebar.open", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"SideEdge", [](std::wstring v) { Send(L"widget", 0, L"sidebar.edge", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"SideScreen", [](std::wstring v) { Send(L"widget", 0, L"sidebar.screen", JsonValue::CreateStringValue(v)); });
            auto events = wd.GetNamedObject(L"calendar", JsonObject()).GetNamedArray(L"events", JsonArray());
            for (uint32_t i = 0; i < events.Size(); i++)
                if (auto b = Find<muxc::Button>(root, L"CalDel" + std::to_wstring(i)))
                    b.Click([i](auto&&, auto&&) { Send(L"calendar", 0, L"removeEvent", JsonValue::CreateNumberValue(i)); });
            auto title = Find<muxc::TextBox>(root, L"CalTitle");
            auto date = Find<muxc::CalendarDatePicker>(root, L"CalDate");
            auto time = Find<muxc::TimePicker>(root, L"CalTime");
            auto yearly = Find<muxc::CheckBox>(root, L"CalYearly");
            auto addBtn = Find<muxc::Button>(root, L"CalAddBtn");
            if (!title || !date || !time || !yearly || !addBtn) return;
            // Opened from a day's "Add event" on the desktop: that day, and the title ready for typing.
            if (!g.eventDate.empty())
            {
                if (auto d = PickerDate(g.eventDate)) date.Date(d);
                g.eventDate.clear();
                title.Loaded([](auto&& sender, auto&&) { sender.template as<muxc::TextBox>().Focus(mux::FocusState::Programmatic); });
            }
            auto add = [t = winrt::make_weak(title), d = winrt::make_weak(date), tm = winrt::make_weak(time), y = winrt::make_weak(yearly)]
            {
                auto title = t.get();
                auto date = d.get();
                auto time = tm.get();
                auto yearly = y.get();
                if (!title || !date || !time || !yearly) return;
                std::wstring what = title.Text().c_str();
                what.erase(0, what.find_first_not_of(L' '));
                what.erase(what.find_last_not_of(L' ') + 1);
                if (what.empty()) { title.Focus(mux::FocusState::Programmatic); return; }
                // The day picked (today when none was), in this PC's time zone.
                SYSTEMTIME st{};
                if (auto v = date.Date())
                {
                    uint64_t ft = winrt::clock::to_file_time(v.Value()).value;
                    FILETIME utc{ (DWORD)ft, (DWORD)(ft >> 32) }, local{};
                    FileTimeToLocalFileTime(&utc, &local);
                    FileTimeToSystemTime(&local, &st);
                }
                else
                    GetLocalTime(&st);
                wchar_t day[16];
                swprintf_s(day, L"%04u-%02u-%02u", st.wYear, st.wMonth, st.wDay);
                std::wstring hm;
                if (auto v = time.SelectedTime())
                {
                    long long m = std::chrono::duration_cast<std::chrono::minutes>(v.Value()).count();
                    wchar_t b[8];
                    swprintf_s(b, L"%02lld:%02lld", (m / 60) % 24, m % 60);
                    hm = b;
                }
                JsonObject e;
                e.SetNamedValue(L"title", JsonValue::CreateStringValue(what));
                e.SetNamedValue(L"date", JsonValue::CreateStringValue(day));
                e.SetNamedValue(L"time", JsonValue::CreateStringValue(hm));
                auto yv = yearly.IsChecked();
                e.SetNamedValue(L"yearly", JsonValue::CreateBooleanValue(yv && yv.Value()));
                Send(L"calendar", 0, L"addEvent", e);
            };
            addBtn.Click([add](auto&&, auto&&) { add(); });
            title.KeyDown([add](auto&&, mux::Input::KeyRoutedEventArgs const& e)
            {
                if (e.Key() != winrt::Windows::System::VirtualKey::Enter) return;
                e.Handled(true);
                add();
            });
        }

        // ------------------------------------------------------------ narrow windows
        // What a page's markup tags is laid out for the page's width (DIPs):
        //   "CardW"     a card with a wide control: the control goes under the text
        //   "CardB"     a card with a button: the same, on a narrower page
        //   "Flow[|w]"  a row of things: one under the other below `w` (600)
        //   "Tiles|n|w" pictures: n to a row, or as few as fit at `w` each
        constexpr double kCardWrap = 560, kButtonWrap = 476, kFlowWrap = 600, kReflowFrom = 780;

        void Reflow(mux::UIElement const& e, double w)
        {
            if (auto ex = e.try_as<muxc::Expander>())
            {
                if (auto c = ex.Content().try_as<mux::UIElement>()) Reflow(c, w - 2);
                return;
            }
            if (auto b = e.try_as<muxc::Border>())
            {
                if (auto c = b.Child()) Reflow(c, w);
                return;
            }
            auto panel = e.try_as<muxc::Panel>();
            if (!panel) return;
            auto kids = panel.Children();
            if (auto grid = e.try_as<muxc::Grid>())
            {
                std::wstring tag = winrt::unbox_value_or<winrt::hstring>(grid.Tag(), L"").c_str();
                auto num = [&](size_t bar) { return bar == std::wstring::npos ? 0.0 : _wtof(tag.c_str() + bar + 1); };
                if ((tag == L"CardW" || tag == L"CardB") && kids.Size())
                {
                    bool under = w < (tag == L"CardW" ? kCardWrap : kButtonWrap);
                    auto c = kids.GetAt(kids.Size() - 1).as<mux::FrameworkElement>();
                    muxc::Grid::SetRow(c, under ? 1 : 0);
                    muxc::Grid::SetColumn(c, under ? 0 : 2);
                    muxc::Grid::SetColumnSpan(c, under ? 3 : 1);
                    c.Margin(mux::ThicknessHelper::FromLengths(0, under ? 8 : 0, 0, 0));
                    // Fixed widths, no wider than the card.
                    std::function<void(mux::UIElement const&)> fit = [&](mux::UIElement const& u)
                    {
                        auto fe = u.try_as<mux::FrameworkElement>();
                        if (fe && !std::isnan(fe.Width()) && (u.try_as<muxc::ComboBox>() || u.try_as<muxc::TextBox>() || u.try_as<muxc::AutoSuggestBox>()))
                            fe.Width(std::clamp(w - 34 - 40, 120.0, (double)kCtlW));
                        else if (auto p = u.try_as<muxc::Grid>(); p && !std::isnan(p.Width()))
                            p.Width(std::clamp(w - 34, 180.0, (double)kCtlW + 40));
                        else if (auto p2 = u.try_as<muxc::Panel>())
                            for (auto const& k : p2.Children()) fit(k);
                    };
                    fit(c);
                }
                else if (tag.rfind(L"Flow", 0) == 0)
                {
                    size_t bar = tag.find(L'|');
                    bool stack = w < (bar == std::wstring::npos ? kFlowWrap : num(bar));
                    int n = (int)kids.Size();
                    for (int i = 0; i < n; i++)
                    {
                        auto c = kids.GetAt(i).as<mux::FrameworkElement>();
                        muxc::Grid::SetRow(c, stack ? i : 0);
                        muxc::Grid::SetColumn(c, stack ? 0 : i);
                        muxc::Grid::SetColumnSpan(c, stack ? n : 1);
                    }
                    grid.RowSpacing(stack ? 8 : 0);
                }
                else if (tag.rfind(L"Tiles|", 0) == 0)
                {
                    size_t bar = tag.find(L'|', 6);
                    int most = _wtoi(tag.c_str() + 6);
                    int n = std::clamp((int)((w + 8) / (num(bar) + 8)), 1, (std::max)(most, 1));
                    auto cols = grid.ColumnDefinitions();
                    if ((int)cols.Size() != n)
                    {
                        while ((int)cols.Size() > n) cols.RemoveAtEnd();
                        while ((int)cols.Size() < n)
                        {
                            muxc::ColumnDefinition d;
                            d.Width(mux::GridLengthHelper::FromValueAndType(1, mux::GridUnitType::Star));
                            cols.Append(d);
                        }
                        auto rows = grid.RowDefinitions();
                        int need = ((int)kids.Size() + n - 1) / n;
                        while ((int)rows.Size() > need) rows.RemoveAtEnd();
                        while ((int)rows.Size() < need)
                        {
                            muxc::RowDefinition d;
                            d.Height(mux::GridLengthHelper::Auto());
                            rows.Append(d);
                        }
                        for (int i = 0; i < (int)kids.Size(); i++)
                        {
                            auto c = kids.GetAt(i).as<mux::FrameworkElement>();
                            muxc::Grid::SetRow(c, i / n);
                            muxc::Grid::SetColumn(c, i % n);
                        }
                    }
                    return;
                }
            }
            for (auto const& k : kids) Reflow(k, w);
        }

        void WireReflow(mux::FrameworkElement const& root)
        {
            auto body = Find<muxc::StackPanel>(root, L"PageBody");
            if (!body) return;
            body.SizeChanged([done = std::make_shared<int>(0)](auto&& sender, mux::SizeChangedEventArgs const& e)
            {
                double w = e.NewSize().Width;
                // (0: a wide page, as its markup is. Every 4 DIPs otherwise: fixed widths follow.)
                int at = w >= kReflowFrom ? 0 : 1 + (int)(w / 4);
                if (at == *done) return;
                *done = at;
                for (auto const& k : sender.template as<muxc::StackPanel>().Children()) Reflow(k, w);
            });
        }

        void Wire(mux::FrameworkElement const& root)
        {
            g_sliders.clear();
            g_colors.clear();
            g_presets.clear();
            WireReflow(root);
            WireWidgets(root);
            for (auto const& t : kTiles)
                WireClip(root, Find<mux::FrameworkElement>(root, L"TileG_" + std::wstring(t.page)), Find<mux::FrameworkElement>(root, L"Clip_t_" + std::wstring(t.page)), false,
                         Find<muxc::Button>(root, L"Tile_" + std::wstring(t.page)));
            WireHome(root);
            WireClip(root, Find<mux::FrameworkElement>(root, L"ClipG_hero"), Find<mux::FrameworkElement>(root, L"Clip_hero"), true);
            if (auto tiles = Find<muxc::VariableSizedWrapGrid>(root, L"Tiles"))
                tiles.SizeChanged([](winrt::Windows::Foundation::IInspectable const& s, mux::SizeChangedEventArgs const& e)
                    {
                        auto w = s.as<muxc::VariableSizedWrapGrid>();
                        double width = e.NewSize().Width;
                        int n = std::max(1, (int)(width / 230));
                        double item = std::floor(width / n);
                        if (std::abs(w.ItemWidth() - item) > 0.5) w.ItemWidth(item);
                    });
            WireFind(root);
            if (auto nav = Find<muxc::NavigationView>(root, L"Nav"))
                nav.SelectionChanged([](auto&&, muxc::NavigationViewSelectionChangedEventArgs const& e)
                {
                    if (g.wiring) return;
                    auto it = e.SelectedItem().try_as<muxc::NavigationViewItem>();
                    if (!it) return;
                    std::wstring tag = winrt::unbox_value_or<winrt::hstring>(it.Tag(), L"").c_str();
                    if (tag.empty()) return;
                    NoteVisit(tag);
                    g.page = tag;
                    if (g.window) g.window.DispatcherQueue().TryEnqueue([] { Guarded(L"another page", [] { SwitchPage(); }); });
                });
            if (auto nav = Find<muxc::NavigationView>(root, L"Nav"))
            {
                nav.Expanding([](auto&&, auto&&) { g.lookOpen = true; });
                nav.Collapsed([](auto&&, auto&&) { g.lookOpen = false; });
            }
            // Home: tiles open their page; switches; quick actions.
            for (auto const& t : kTiles)
            {
                std::wstring tag = t.page;
                if (auto b = Find<muxc::Button>(root, L"Tile_" + tag))
                    b.Click([tag](auto&&, auto&&) { GoTo(tag); });
                if (t.scope) OnToggle(root, L"HomeT_" + tag, t.scope, t.key);
            }
            OnClick(root, L"HomeSort", L"sorting", 0, L"now");
            OnClick(root, L"HomeSave", L"saved", 0, L"now");
            if (auto b = Find<muxc::Button>(root, L"HomeRules")) b.Click([](auto&&, auto&&) { GoTo(L"rules"); });
            // General
            OnToggle(root, L"Autostart", L"app", L"autostart");
            OnToggle(root, L"ExplorerMenus", L"app", L"explorerMenus");
            OnToggle(root, L"UpdateAuto", L"update", L"auto");
            WireBeta(root);
            OnClick(root, L"UpdateNow", L"update", 0, L"now");
            OnClick(root, L"UpdateInstall", L"update", 0, L"install");
            OnClick(root, L"HomeUpdate", L"update", 0, L"install");
            OnToggle(root, L"LockAll", L"app", L"lockAll");
            OnToggle(root, L"Privacy", L"app", L"privacy");
            OnCombo(root, L"Language", [](std::wstring v) { Send(L"app", 0, L"language", JsonValue::CreateStringValue(v)); });
            OnClick(root, L"Disable", L"app", 0, L"disable");
            // Report a bug
            if (auto b = Find<muxc::Button>(root, L"BugForm"))
                b.Click([](auto&&, auto&&)
                    {
                        auto url = BugUrl();
                        Log(L"settings: bug form %s", url.c_str());
                        ShellExecuteW(nullptr, L"open", url.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
                    });
            if (auto b = Find<muxc::Button>(root, L"BugLogs"))
                b.Click([](auto&&, auto&&)
                    {
                        auto dir = LogsDir();
                        if (!dir.empty()) ShellExecuteW(nullptr, L"open", dir.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
                    });
            // Boxes
            WireStyle(root, L"Def", L"default", 0);
            OnClick(root, L"ApplyAll", L"default", 0, L"applyAll");
            for (auto const& bx : g.data.GetNamedArray(L"boxes", JsonArray()))
            {
                double id = bx.GetObject().GetNamedNumber(L"id");
                std::wstring p = L"Box" + std::to_wstring((long long)id);
                WireStyle(root, p, L"box", id);
                OnText(root, p + L"Title", L"box", id, L"title");
                OnClick(root, p + L"Remove", L"box", id, L"remove");
                if (auto ex = Find<muxc::Expander>(root, p + L"Exp"))
                {
                    long long key = (long long)id;
                    ex.Expanding([key](auto&&, auto&&) { g.expanded.insert(key); });
                    ex.Collapsed([key](auto&&, auto&&) { g.expanded.erase(key); });
                }
            }
            // Look
            for (auto const& pv : g.data.GetNamedObject(L"look", JsonObject()).GetNamedArray(L"presets", JsonArray()))
            {
                std::wstring id = pv.GetObject().GetNamedString(L"id").c_str();
                if (auto b = Find<muxc::Button>(root, L"Preset_" + id))
                {
                    g_presets.emplace_back(id, b);
                    b.Click([id](auto&&, auto&&) { Send(L"look", 0, L"preset", JsonValue::CreateStringValue(id)); });
                }
            }
            PaintPresets();
            {
                OnCombo(root, L"LookBar", [](std::wstring v)
                {
                    Send(L"look", 0, L"titleBar", JsonValue::CreateStringValue(v));
                    g_nums[L"LookBand"].enabled = v == L"band";
                    PaintNums();
                    PaintPresets(true);
                });
                OnCombo(root, L"LookAlign", [](std::wstring v) { Send(L"look", 0, L"align", JsonValue::CreateStringValue(v)); PaintPresets(true); });
                auto num = [&](const wchar_t* name, const wchar_t* key, double per)
                {
                    OnSlider(root, name, [key, per](double v)
                    {
                        Send(L"look", 0, key, JsonValue::CreateNumberValue(v / per));
                        PaintPresets(true);
                    });
                };
                num(L"LookBand", L"band", 100);
                num(L"LookSize", L"titleSize", 1);
                num(L"LookRadius", L"radius", 1);
            }
            // Sorting rules
            OnClick(root, L"SortNow", L"sorting", 0, L"now");
            OnToggle(root, L"KeepSorted", L"sorting", L"keep");
            OnCombo(root, L"NewTo", [](std::wstring v) { Send(L"sorting", 0, L"newTo", JsonValue::CreateNumberValue(v.empty() ? 0 : _wtof(v.c_str()))); });
            OnClick(root, L"AddRule", L"rules", 0, L"add");
            for (auto const& rv : g.data.GetNamedObject(L"sorting", JsonObject()).GetNamedArray(L"rules", JsonArray()))
            {
                double id = rv.GetObject().GetNamedNumber(L"id");
                std::wstring p = L"R" + std::to_wstring((long long)id);
                OnToggle(root, p + L"On", L"rules", L"enabled", id);
                OnCombo(root, p + L"Kind", [id](std::wstring v) { Send(L"rules", id, L"kind", JsonValue::CreateStringValue(v)); });
                OnCombo(root, p + L"Op", [id](std::wstring v) { Send(L"rules", id, L"op", JsonValue::CreateStringValue(v)); });
                OnText(root, p + L"Val", L"rules", id, L"value");
                if (auto nb = Find<muxc::NumberBox>(root, p + L"Val"))
                    nb.ValueChanged([id](muxc::NumberBox const& s, muxc::NumberBoxValueChangedEventArgs const& e)
                    {
                        if (g.wiring) return;
                        // (Emptied: what it was.)
                        if (std::isnan(e.NewValue())) { if (!std::isnan(e.OldValue())) s.Value(e.OldValue()); return; }
                        Send(L"rules", id, L"value", JsonValue::CreateStringValue(Num(e.NewValue())));
                    });
                OnCombo(root, p + L"Target", [id](std::wstring v) { Send(L"rules", id, L"target", JsonValue::CreateNumberValue(_wtof(v.c_str()))); });
                OnClick(root, p + L"Up", L"rules", id, L"up");
                OnClick(root, p + L"Down", L"rules", id, L"down");
                OnClick(root, p + L"Del", L"rules", id, L"delete");
            }
            // Tabs
            OnCombo(root, L"TabStyle", [](std::wstring v) { Send(L"tabs", 0, L"style", JsonValue::CreateStringValue(v)); });
            OnToggle(root, L"TabHover", L"tabs", L"hoverSwitch");
            OnToggle(root, L"ExSmooth", L"extras", L"smoothScroll");
            OnToggle(root, L"ExCount", L"extras", L"dragCount");
            OnToggle(root, L"ExLift", L"extras", L"liftBox");
            OnToggle(root, L"ExWheel", L"extras", L"ctrlWheel");
            OnToggle(root, L"TabCombine", L"tabs", L"combine");
            // A–Z index
            OnToggle(root, L"AzBar", L"az", L"letterBar");
            OnToggle(root, L"AzTags", L"az", L"letterTags");
            for (auto const& bx : g.data.GetNamedArray(L"boxes", JsonArray()))
            {
                double id = bx.GetObject().GetNamedNumber(L"id");
                OnToggle(root, L"Az" + std::to_wstring((long long)id), L"box", L"az", id);
                OnToggle(root, L"Stay" + std::to_wstring((long long)id), L"box", L"stayVisible", id);
            }
            OnToggle(root, L"HideDbl", L"hide", L"doubleClick");
            {
                auto known = g.data.GetNamedObject(L"folderBoxes", JsonObject()).GetNamedArray(L"known", JsonArray());
                for (uint32_t i = 0; i < known.Size(); i++)
                    if (auto b = Find<muxc::Button>(root, L"FbNew" + std::to_wstring(i)))
                    {
                        winrt::hstring path = known.GetObjectAt(i).GetNamedString(L"path");
                        b.Click([path](auto&&, auto&&) { Send(L"folderbox", 0, L"new", JsonValue::CreateStringValue(path)); });
                    }
            }
            OnCombo(root, L"AboveKey", [](std::wstring v) { Send(L"above", 0, L"hotkey", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"AboveCorner", [](std::wstring v) { Send(L"above", 0, L"corner", JsonValue::CreateStringValue(v)); });
            OnToggle(root, L"AboveDim", L"above", L"dim");
            OnToggle(root, L"AboveSide", L"above", L"sidebar");
            if (auto b = Find<muxc::Button>(root, L"AboveNow"))
                b.Click([](auto&&, auto&&)
                {
                    // The core puts its window in front: let it.
                    AllowSetForegroundWindow(ASFW_ANY);
                    Send(L"above", 0, L"now", JsonValue::CreateBooleanValue(true));
                });
            // Desktop pages
            OnToggle(root, L"PgOn", L"pages", L"enabled");
            OnToggle(root, L"PgAlt", L"pages", L"altKeys");
            OnToggle(root, L"PgSwipe", L"pages", L"swipe");
            OnToggle(root, L"PgMiddle", L"pages", L"middleDrag");
            OnToggle(root, L"PgBoth", L"pages", L"bothDrag");
            OnToggle(root, L"PgEdgePull", L"pages", L"edgePull");
            OnToggle(root, L"PgEdgeDrag", L"pages", L"edgeDrag");
            OnToggle(root, L"PgAnimate", L"pages", L"animate");
            OnToggle(root, L"PgBounce", L"pages", L"bounce");
            OnToggle(root, L"PgShowName", L"pages", L"showName");
            OnToggle(root, L"PgScreenNotice", L"pages", L"screenNotice");
            OnCombo(root, L"PgNewFiles", [](std::wstring v) { Send(L"pages", 0, L"newFiles", JsonValue::CreateStringValue(v)); });
            OnClick(root, L"PgNew", L"pages", 0, L"new");
            for (auto const& e : g.data.GetNamedObject(L"pages", JsonObject()).GetNamedArray(L"list", JsonArray()))
            {
                double id = e.GetObject().GetNamedNumber(L"id");
                std::wstring s = std::to_wstring((long long)id);
                using P = std::pair<const wchar_t*, const wchar_t*>;
                for (auto [name, key] : { P{ L"PgGo", L"go" }, P{ L"PgRen", L"rename" }, P{ L"PgUp", L"up" }, P{ L"PgDown", L"down" }, P{ L"PgDel", L"delete" } })
                    if (auto b = Find<muxc::Button>(root, name + s))
                        b.Click([key = key, id](auto&&, auto&&) { Send(L"pages", 0, key, JsonValue::CreateNumberValue(id)); });
            }
            // Saved layouts
            OnClick(root, L"SaveNow", L"saved", 0, L"now");
            OnClick(root, L"ExportAll", L"transfer", 0, L"export");
            OnClick(root, L"ImportAll", L"transfer", 0, L"import");
            OnToggle(root, L"SavedMenu", L"saved", L"inMenu");
            for (const wchar_t* k : { L"list", L"backups" })
                for (auto const& e : g.data.GetNamedObject(L"saved", JsonObject()).GetNamedArray(k, JsonArray()))
                {
                    double id = e.GetObject().GetNamedNumber(L"id");
                    std::wstring s = std::to_wstring((long long)id);
                    OnClick(root, L"Restore" + s, L"saved", id, L"restore");
                    OnClick(root, L"DelSaved" + s, L"saved", id, L"delete");
                }
            WireSelect(root);
            // Icons
            WireColor(root, L"IconTint", [] { return g.data.GetNamedObject(L"icons", JsonObject()); }, L"tint", [](std::wstring v) { Send(L"icons", 0, L"tint", JsonValue::CreateStringValue(v)); });
            OnToggle(root, L"IconBlend", L"icons", L"blend");
            OnToggle(root, L"IconDesk", L"icons", L"desktop");
            OnToggle(root, L"IconBlendBoxes", L"icons", L"blendBoxes");
            OnToggle(root, L"IconFullHover", L"icons", L"fullHover");
            OnToggle(root, L"IconFullActive", L"icons", L"fullActive");
            OnToggle(root, L"TitlesHover", L"look", L"titlesHover");
            OnToggle(root, L"TitleButtons", L"look", L"titleButtons");
            OnCombo(root, L"LookFont", [](std::wstring v) { Send(L"look", 0, L"titleFont", JsonValue::CreateStringValue(v)); });
            OnCombo(root, L"LookWeight", [](std::wstring v) { Send(L"look", 0, L"titleWeight", JsonValue::CreateStringValue(v)); });
            {
                OnCombo(root, L"LookOutline", [](std::wstring v)
                {
                    Send(L"look", 0, L"outline", JsonValue::CreateStringValue(v));
                    g_nums[L"LookOutlineW"].enabled = v != L"none";
                    PaintNums();
                });
                OnSlider(root, L"LookOutlineW", [](double v) { Send(L"look", 0, L"outlineW", JsonValue::CreateNumberValue(v)); });
            }
            OnToggle(root, L"ScrollHover", L"look", L"scrollHover");
            OnSlider(root, L"IconTintS", [](double v) { Send(L"icons", 0, L"tintStrength", JsonValue::CreateNumberValue(v / 100.0)); });
            OnSlider(root, L"IconBlendS", [](double v) { Send(L"icons", 0, L"blendStrength", JsonValue::CreateNumberValue(v / 100.0)); });
            for (auto const& bx : g.data.GetNamedArray(L"boxes", JsonArray()))
            {
                double id = bx.GetObject().GetNamedNumber(L"id");
                std::wstring n = std::to_wstring((long long)id);
                WireColor(root, L"Tint" + n, ItemOwner(false, id), L"tint", [id](std::wstring v) { Send(L"box", id, L"tint", JsonValue::CreateStringValue(v)); });
                OnCombo(root, L"Blend" + n, [id](std::wstring v) { Send(L"box", id, L"blend", JsonValue::CreateStringValue(v)); });
            }
            // Search
            OnToggle(root, L"SearchField", L"search", L"field");
            OnToggle(root, L"TypeSearch", L"search", L"typeToSearch");
            OnToggle(root, L"SearchResults", L"search", L"results");
            OnToggle(root, L"SearchHideToggle", L"search", L"hideToggle");
            OnCombo(root, L"SearchPosition", [](std::wstring v) { Send(L"search", 0, L"position", JsonValue::CreateStringValue(v)); });
            // Roll-up
            OnToggle(root, L"RollEdges", L"rollup", L"edges");
            OnToggle(root, L"RollDbl", L"rollup", L"doubleClick");
            OnCombo(root, L"RollReveal", [](std::wstring v) { Send(L"rollup", 0, L"reveal", JsonValue::CreateStringValue(v)); });
            PaintColors();
        }

        void Build();
        void Update();

        // The new page's cards rise into place as Windows Settings' do: from a little below,
        // quickly at first and then settling (its decelerate curve), fading in at the start.
        // `move` is the frame around `body`: an element with an OpacityTransition (the body) must
        // not have its composition visual taken (WinUI ends the process).
        void Rise(mux::UIElement const& move, mux::UIElement const& body)
        {
            auto vis = mux::Hosting::ElementCompositionPreview::GetElementVisual(move);
            auto comp = vis.Compositor();
            auto a = comp.CreateVector3KeyFrameAnimation();
            auto ease = comp.CreateCubicBezierEasingFunction({ 0.1f, 0.9f }, { 0.2f, 1.0f });
            a.InsertKeyFrame(0.0f, { 0.0f, 120.0f, 0.0f });
            a.InsertKeyFrame(1.0f, { 0.0f, 0.0f, 0.0f }, ease);
            a.Duration(std::chrono::milliseconds(380));
            vis.StartAnimation(L"Translation", a);
            body.Opacity(1.0);
        }

        // Another page: only the page is replaced (the navigation keeps its selection marker
        // gliding to the new entry). As in Windows Settings the title changes at once, the old
        // cards fade out quickly, and then the new ones rise into place (see Rise).
        // The page to show next, made while the one before fades out, and its markup (as
        // `shownXaml`).
        std::wstring g_nextXaml;
        mux::FrameworkElement MakePage(bool anim)
        {
            mux::FrameworkElement page{ nullptr };
            Guarded(L"page XAML", [&]
                {
                    double tm = NowMs();
                    std::wstring x = PageXaml(CurrentPage(), anim);
                    g_nextXaml = PageXaml(CurrentPage(), false);
                    double tl = NowMs();
                    page = LoadXaml(x);
                    if (Timing()) Log(L"settings timing: page %s: markup made in %.1f ms, read in %.1f ms", g.page.c_str(), tl - tm, NowMs() - tl);
                });
            return page;
        }

        // A group (or card) opened from the desktop, at the top of the page: all of it in view
        // below its header, not just its edge at the bottom.
        void BringToTop(mux::UIElement const& e)
        {
            mux::BringIntoViewOptions o;
            o.VerticalAlignmentRatio(0.0);
            e.StartBringIntoView(o);
        }

        void ShowPage(mux::FrameworkElement page, bool anim)
        {
            if (!g.window) return;
            auto old = g.window.Content().try_as<mux::FrameworkElement>();
            auto nav = old ? Find<muxc::NavigationView>(old, L"Nav") : muxc::NavigationView{ nullptr };
            if (!nav || !page) return Build();
            auto body = anim ? Find<mux::UIElement>(page, L"PageBody") : mux::UIElement{ nullptr };
            auto move = anim ? Find<mux::UIElement>(page, L"PageMove") : mux::UIElement{ nullptr };
            if (body && move)
            {
                mux::Hosting::ElementCompositionPreview::SetIsTranslationEnabled(move, true);
                mux::Hosting::ElementCompositionPreview::GetElementVisual(move).Properties().InsertVector3(L"Translation", { 0.0f, 120.0f, 0.0f });
            }
            else body = nullptr;
            g.wiring = true;
            g.builtPage = g.page;
            g.movedNames = nullptr;
            g.moved = false;
            g.shownXaml = std::move(g_nextXaml);
            double tp = NowMs();
            nav.Content(page);
            double tw = NowMs();
            Wire(page);
            if (Timing()) Log(L"settings timing: page %s: put in in %.1f ms, wired in %.1f ms", g.page.c_str(), tw - tp, NowMs() - tw);
            if (!g.focusExp.empty())
            {
                winrt::weak_ref<mux::FrameworkElement> focus{ Find<mux::FrameworkElement>(page, g.focusExp) };
                g.focusExp.clear();
                page.Loaded([focus](auto&& sender, auto&&)
                    {
                        sender.template as<mux::FrameworkElement>().DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [focus]
                            {
                                if (auto f = focus.get()) BringToTop(f);
                            });
                    });
            }
            else
                DeferLater(page);
            // (Weak: the page's own handler holding it, or its child, would keep every page
            // switched away from alive.)
            winrt::weak_ref<mux::UIElement> weakBody{ body }, weakMove{ move };
            page.Loaded([weakBody, weakMove](auto&& sender, auto&&)
            {
                // Laid out and still invisible: now it comes in.
                auto body = weakBody.get();
                auto move = weakMove.get();
                if (body && move) Rise(move, body);
                auto page = sender.template as<mux::FrameworkElement>();
                page.DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, []
                    {
                        g.wiring = false;
                        if (std::exchange(g.changedMeanwhile, false)) Guarded(L"a refresh", [] { Update(); });
                    });
            });
        }

        // The page that comes next, waiting for the old one to fade out (see SwitchPage).
        mux::FrameworkElement g_nextPage{ nullptr };

        // The core hears which page is shown (the sidebar stays out while its widget's is).
        std::wstring g_toldPage;
        void TellPage()
        {
            if (g.page == g_toldPage || !g.send) return;
            g_toldPage = g.page;
            JsonObject o;
            o.SetNamedValue(L"scope", JsonValue::CreateStringValue(L"win"));
            o.SetNamedValue(L"key", JsonValue::CreateStringValue(L"page"));
            o.SetNamedValue(L"value", JsonValue::CreateStringValue(g.page));
            g.send(o);
        }

        void SwitchPage()
        {
            if (!g.window) return;
            TellPage();
            // Picked again while it shows (selection raised twice): nothing to do.
            if (g.page == g.builtPage && !(g.switchTimer && g.switchTimer.IsRunning())) return;
            // Windows' "Animation effects" off: the page just appears.
            BOOL anim = TRUE;
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &anim, 0);
            auto root = g.window.Content().try_as<mux::FrameworkElement>();
            auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr };
            auto shown = nav ? nav.Content().try_as<mux::FrameworkElement>() : mux::FrameworkElement{ nullptr };
            auto oldBody = shown ? Find<mux::UIElement>(shown, L"PageBody") : mux::UIElement{ nullptr };
            if (!anim || !oldBody) return ShowPage(MakePage(anim != FALSE), anim != FALSE);
            // As in Windows Settings: the title at once; the old cards fade out quickly; the new
            // page (made meanwhile) once they are gone.
            if (auto t = Find<muxc::TextBlock>(shown, L"PageTitle")) t.Text(g.data.GetNamedObject(L"strings", JsonObject()).GetNamedString(CurrentPage()->title, CurrentPage()->title));
            mux::ScalarTransition fade;
            fade.Duration(std::chrono::milliseconds(90));
            oldBody.OpacityTransition(fade);
            oldBody.Opacity(0.0);
            if (!g.switchTimer)
            {
                g.switchTimer = g.window.DispatcherQueue().CreateTimer();
                g.switchTimer.IsRepeating(false);
                g.switchTimer.Tick([](auto&&, auto&&)
                    {
                        auto page = g_nextPage;
                        g_nextPage = nullptr;
                        Guarded(L"another page", [&] { ShowPage(page, true); });
                    });
            }
            g.switchTimer.Stop();
            auto t0 = std::chrono::steady_clock::now();
            g_nextPage = MakePage(true);
            // What is left of the fade after making the page (at least a frame).
            auto spent = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0);
            g.switchTimer.Interval(std::max(std::chrono::milliseconds(16), std::chrono::milliseconds(95) - spent));
            g.switchTimer.Start();
        }


        // ------------------------------------------------------------ refreshing in place
        // The core sends the data again after every change (one made here, or on the desktop).
        // Building the window anew for that lost the scroll position, the focus and the clip,
        // and blinked: the page is updated where it is instead. Values the controls show are set
        // on them; only a page that changed its shape (a rule added, a box gone) gets new cards,
        // in the same scroller, so it stays where it was scrolled to.

        // A page's markup without what its controls show (switches, checks, picks, sliders,
        // typed text, open groups, named texts): equal for two pages whose controls can be set
        // from one to the other.
        std::wstring Shape(const std::wstring& x)
        {
            static const std::pair<const wchar_t*, const wchar_t*> kValues[] = {
                { L"<ToggleSwitch ", L" IsOn=\"" }, { L"<CheckBox ", L" IsChecked=\"" }, { L"<ComboBoxItem ", L" IsSelected=\"" },
                { L"<Expander ", L" IsExpanded=\"" }, { L"<Slider ", L" Value=\"" }, { L"<NumberBox ", L" Value=\"" }, { L"<TextBox ", L" Text=\"" }, { L"<TextBlock x:Name=", L" Text=\"" } };
            std::wstring o;
            o.reserve(x.size());
            size_t i = 0;
            while (i < x.size())
            {
                size_t lt = x.find(L'<', i);
                size_t gt = lt == std::wstring::npos ? lt : x.find(L'>', lt);
                if (gt == std::wstring::npos) { o.append(x, i, std::wstring::npos); break; }
                o.append(x, i, lt - i);
                std::wstring tag = x.substr(lt, gt - lt + 1);
                for (auto const& [el, attr] : kValues)
                    if (tag.compare(0, wcslen(el), el) == 0)
                        for (size_t p; (p = tag.find(attr)) != std::wstring::npos;)
                        {
                            size_t q = tag.find(L'"', p + wcslen(attr));
                            if (q == std::wstring::npos) break;
                            tag.erase(p, q + 1 - p);
                        }
                o += tag;
                i = gt + 1;
            }
            return o;
        }

        // The pick a combo box's markup makes (-1: none).
        int Picked(muxc::ComboBox const& c)
        {
            auto items = c.Items();
            for (uint32_t i = 0; i < items.Size(); i++)
                if (auto it = items.GetAt(i).try_as<muxc::ComboBoxItem>(); it && it.IsSelected()) return (int)i;
            return c.SelectedIndex();
        }

        // Set what `fresh` (the page made from the new data) shows on the page that is there.
        // Text being typed is left alone.
        void SyncValues(mux::FrameworkElement const& shown, mux::FrameworkElement const& fresh, const std::wstring& xaml)
        {
            size_t changed = 0;
            // Moved cards: every named element of the page, found in one walk.
            std::map<std::wstring, mux::DependencyObject> named;
            if (g.moved)
            {
                std::function<void(mux::DependencyObject const&)> walk = [&](mux::DependencyObject const& o)
                {
                    if (auto fe = o.try_as<mux::FrameworkElement>(); fe && !fe.Name().empty()) named.emplace(fe.Name().c_str(), o);
                    int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
                    for (int i = 0; i < n; i++) walk(mux::Media::VisualTreeHelper::GetChild(o, i));
                };
                walk(shown);
            }
            for (size_t p = 0; (p = xaml.find(L"x:Name=\"", p)) != std::wstring::npos;)
            {
                p += 8;
                size_t q = xaml.find(L'"', p);
                if (q == std::wstring::npos) break;
                std::wstring name = xaml.substr(p, q - p);
                p = q;
                auto nw = fresh.FindName(name);
                mux::DependencyObject od{ nullptr };
                if (g.moved) { if (auto it = named.find(name); it != named.end()) od = it->second; }
                else od = shown.FindName(name).try_as<mux::DependencyObject>();
                if (!nw || !od) continue;
                if (auto n0 = nw.try_as<muxc::ToggleSwitch>())
                {
                    if (auto b = od.try_as<muxc::ToggleSwitch>(); b && b.IsOn() != n0.IsOn()) { b.IsOn(n0.IsOn()); changed++; }
                }
                else if (auto n1 = nw.try_as<muxc::CheckBox>())
                {
                    bool v = n1.IsChecked() && n1.IsChecked().Value();
                    if (auto b = od.try_as<muxc::CheckBox>(); b && (b.IsChecked() && b.IsChecked().Value()) != v) { b.IsChecked(v); changed++; }
                }
                else if (auto n2 = nw.try_as<muxc::ComboBox>())
                {
                    int v = Picked(n2);
                    if (auto b = od.try_as<muxc::ComboBox>(); b && v >= 0 && b.SelectedIndex() != v && !b.IsDropDownOpen()) { b.SelectedIndex(v); changed++; }
                }
                else if (auto n3 = nw.try_as<muxc::Slider>())
                {
                    if (auto b = od.try_as<muxc::Slider>(); b && std::fabs(b.Value() - n3.Value()) > 0.01 && b.FocusState() == mux::FocusState::Unfocused) { b.Value(n3.Value()); changed++; }
                }
                else if (auto n7 = nw.try_as<muxc::NumberBox>())
                {
                    if (auto b = od.try_as<muxc::NumberBox>(); b && b.Value() != n7.Value() && b.FocusState() == mux::FocusState::Unfocused) { b.Value(n7.Value()); changed++; }
                }
                else if (auto n4 = nw.try_as<muxc::TextBox>())
                {
                    if (auto b = od.try_as<muxc::TextBox>(); b && b.Text() != n4.Text() && b.FocusState() == mux::FocusState::Unfocused) { b.Text(n4.Text()); changed++; }
                }
                else if (auto n5 = nw.try_as<muxc::Expander>())
                {
                    if (auto b = od.try_as<muxc::Expander>(); b && b.IsExpanded() != n5.IsExpanded()) { b.IsExpanded(n5.IsExpanded()); changed++; }
                }
                else if (auto n6 = nw.try_as<muxc::TextBlock>())
                {
                    if (auto b = od.try_as<muxc::TextBlock>(); b && b.Text() != n6.Text()) { b.Text(n6.Text()); changed++; }
                }
            }
            if (changed) Log(L"settings: %zu value(s) set in place", changed);
        }

        // Show the new data on the page that is there. False: it cannot be (build the window).
        bool Refresh()
        {
            auto cur = CurrentPage();
            std::wstring x = PageXaml(cur, false);
            if (x == g.shownXaml) return true;
            auto root = g.window.Content().try_as<mux::FrameworkElement>();
            auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr };
            auto shown = nav ? nav.Content().try_as<mux::FrameworkElement>() : mux::FrameworkElement{ nullptr };
            auto sv = shown ? Find<muxc::ScrollViewer>(shown, L"Scroll") : muxc::ScrollViewer{ nullptr };
            if (!sv) return false;
            mux::FrameworkElement fresh{ nullptr };
            if (!Guarded(L"page XAML", [&] { fresh = LoadXaml(x); })) return false;
            g.wiring = true;
            if (Shape(x) == Shape(g.shownXaml))
                SyncValues(shown, fresh, x);
            else
            {
                // New cards in the same scroller (it keeps its position; the content is moved
                // out of the page it was made in, after its controls were wired there).
                auto fsv = Find<muxc::ScrollViewer>(fresh, L"Scroll");
                auto content = fsv ? fsv.Content() : nullptr;
                if (!content) { g.wiring = false; return false; }
                g.moved = false;  // (its names are its own: no walk for the ones a page lacks)
                Wire(fresh);
                fsv.Content(nullptr);
                sv.Content(content);
                g.movedNames = fresh;
                g.moved = true;
                Log(L"settings: page %s changed, its cards made again", g.page.c_str());
            }
            PaintSel();
            PaintNums();
            PaintColors();
            PaintPresets();
            g.shownXaml = x;
            g.window.DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [] { g.wiring = false; });
            return true;
        }

        void Build()
        {
            if (!g.window) return;
            TellPage();
            // The same page keeps its scroll position across refreshes; another page starts at the top.
            double scroll = 0;
            if (g.page == g.builtPage)
                if (auto old = g.window.Content().try_as<mux::FrameworkElement>())
                    if (auto nav = Find<muxc::NavigationView>(old, L"Nav"))
                        if (auto shown = nav.Content().try_as<mux::FrameworkElement>())
                            if (auto sv = Find<muxc::ScrollViewer>(shown, L"Scroll")) scroll = sv.VerticalOffset();
            mux::FrameworkElement root{ nullptr };
            double tm = NowMs();
            std::wstring page;
            double tl = 0;
            // (A page on its way in by SwitchPage is not shown anymore: this is.)
            if (g.switchTimer) g.switchTimer.Stop();
            g_nextPage = nullptr;
            g.changedMeanwhile = false;
            if (!Guarded(L"page XAML", [&]
                {
                    page = PageXaml(CurrentPage(), false);
                    tl = NowMs();
                    root = LoadXaml(BuildXaml(page));
                }))
                return;
            if (Timing())
                Log(L"settings timing: markup made in %.1f ms, read in %.1f ms", tl - tm, NowMs() - tl);
            g.wiring = true;
            g.builtPage = g.page;
            g.movedNames = nullptr;
            g.moved = false;
            g.shownXaml = std::move(page);
            g.stringsSig = g.data.GetNamedObject(L"strings", JsonObject()).Stringify().c_str();
            g.window.Content(root);
            g.window.SetTitleBar(Find<mux::UIElement>(root, L"TitleBar"));
            Wire(root);
            WireHistory(root);
            if (scroll == 0 && g.focusExp.empty()) DeferLater(root);
            // Opened from a box's or a widget's menu: its group open and in view.
            mux::FrameworkElement focus{ nullptr };
            if (!g.focusExp.empty())
                focus = Find<mux::FrameworkElement>(root, g.focusExp);
            g.focusExp.clear();
            // Control events raised while the tree loads (initial selection) are not changes.
            winrt::weak_ref<mux::FrameworkElement> weakRoot{ root };
            winrt::weak_ref<mux::FrameworkElement> weakFocus{ focus };
            root.Loaded([weakRoot, scroll, weakFocus](auto&&, auto&&)
            {
                auto root = weakRoot.get();
                if (!root) return;
                // Where it was, before it is first drawn (not a frame at the top first).
                if (auto sv = scroll > 0 && !weakFocus.get() ? Find<muxc::ScrollViewer>(root, L"Scroll") : muxc::ScrollViewer{ nullptr })
                    sv.ChangeView(nullptr, scroll, nullptr, true);
                root.DispatcherQueue().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [weakFocus]
                {
                    if (auto focus = weakFocus.get()) BringToTop(focus);
                    g.wiring = false;
                });
            });
        }

        // The data changed while a page was being switched: the page is brought up to it.
        void Update()
        {
            if (!g.window) return;
            if (g.stringsSig != std::wstring(g.data.GetNamedObject(L"strings", JsonObject()).Stringify().c_str()) || !Refresh()) Build();
        }

        // Tests (DBX_SETTINGS_TIMING=1): when the window opened at `t0` is first drawn and when the
        // pictures of its page are in.
        void TimeOpen(double t0)
        {
            if (!Timing()) return;
            auto root = g.window.Content().try_as<mux::FrameworkElement>();
            if (!root) return;
            Log(L"settings timing: page markup %zu chars", g.shownXaml.size());
            auto frame = std::make_shared<winrt::event_token>();
            *frame = mux::Media::CompositionTarget::Rendered([t0, frame](auto&&, auto&&)
                {
                    mux::Media::CompositionTarget::Rendered(*frame);
                    Log(L"settings timing: first frame at %.0f ms", NowMs() - t0);
                });
            root.Loaded([t0](auto&& sender, auto&&)
                {
                    auto left = std::make_shared<int>(0);
                    int total = 0;
                    std::function<void(mux::DependencyObject const&)> walk = [&](mux::DependencyObject const& o)
                    {
                        auto bmp = [&](mux::Media::Brush const& b)
                        {
                            auto ib = b ? b.try_as<mux::Media::ImageBrush>() : nullptr;
                            auto bi = ib ? ib.ImageSource().try_as<mux::Media::Imaging::BitmapImage>() : nullptr;
                            if (!bi) return;
                            total++;
                            if (bi.PixelWidth() > 0) return;
                            ++*left;
                            bi.ImageOpened([t0, left](auto&&, auto&&)
                                {
                                    if (--*left == 0) Log(L"settings timing: all pictures in at %.0f ms", NowMs() - t0);
                                });
                        };
                        if (auto b = o.try_as<muxc::Border>()) bmp(b.Background());
                        int n = mux::Media::VisualTreeHelper::GetChildrenCount(o);
                        for (int i = 0; i < n; i++) walk(mux::Media::VisualTreeHelper::GetChild(o, i));
                    };
                    walk(sender.template as<mux::DependencyObject>());
                    Log(L"settings timing: loaded at %.0f ms, %d picture(s), %d still loading", NowMs() - t0, total, *left);
                });
        }

        // Keeps the settings window at least 640 x 500 (at 100% scale), like Windows Settings keeps
        // room for its navigation and a card.
        LRESULT CALLBACK MinSizeProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR id, DWORD_PTR)
        {
            if (msg == WM_GETMINMAXINFO)
            {
                LRESULT r = DefSubclassProc(hwnd, msg, wp, lp);
                UINT dpi = GetDpiForWindow(hwnd);
                auto mmi = reinterpret_cast<MINMAXINFO*>(lp);
                mmi->ptMinTrackSize.x = std::max<LONG>(mmi->ptMinTrackSize.x, MulDiv(640, dpi, 96));
                mmi->ptMinTrackSize.y = std::max<LONG>(mmi->ptMinTrackSize.y, MulDiv(500, dpi, 96));
                return r;
            }
            if (msg == WM_NCDESTROY) RemoveWindowSubclass(hwnd, MinSizeProc, id);
            return DefSubclassProc(hwnd, msg, wp, lp);
        }

        // The app's icon (one for all windows: one was left behind by each).
        HICON AppIcon()
        {
            static HICON ico = (HICON)LoadImageW(GetModuleHandleW(nullptr), MAKEINTRESOURCEW(1), IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_SHARED);
            return ico;
        }

        void MakeWindow()
        {
            g.window = mux::Window();
            g.window.SystemBackdrop(mux::Media::MicaBackdrop());
            g.window.ExtendsContentIntoTitleBar(true);
            auto aw = g.window.AppWindow();
            g.hwnd = winrt::Microsoft::UI::GetWindowFromWindowId(aw.Id());
            // The app icon (resource 1, res/deskboxes.rc) on the title bar and the taskbar.
            if (HICON ico = AppIcon())
                aw.SetIcon(winrt::Microsoft::UI::GetIconIdFromIcon(ico));
            aw.TitleBar().PreferredHeightOption(winrt::Microsoft::UI::Windowing::TitleBarHeightOption::Tall);
            // ~ Windows Settings' default size, centered on the work area of the pointer's monitor.
            POINT pt{}; GetCursorPos(&pt);
            HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
            MONITORINFO mi{ sizeof(mi) }; GetMonitorInfoW(mon, &mi);
            UINT dpiX = 96, dpiY = 96;
            using GetDpiForMonitorFn = HRESULT(WINAPI*)(HMONITOR, int, UINT*, UINT*);
            if (auto shcore = LoadLibraryW(L"shcore.dll"))
                if (auto f = reinterpret_cast<GetDpiForMonitorFn>(GetProcAddress(shcore, "GetDpiForMonitor"))) f(mon, 0, &dpiX, &dpiY);
            int w = MulDiv(1040, dpiX, 96), h = MulDiv(820, dpiX, 96);
            auto& wa = mi.rcWork;
            w = std::min<int>(w, wa.right - wa.left); h = std::min<int>(h, wa.bottom - wa.top);
            aw.MoveAndResize({ wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2, w, h });
            // Not smaller than the navigation and a settings card need.
            SetWindowSubclass(g.hwnd, MinSizeProc, 1, 0);
            // Tests (DBX_UI_LAG=1): how late the UI thread is (a 10 ms timer's worst lateness and
            // the share of time it was busy, every 2 s): how late clicks and typing are answered.
            if (GetEnvironmentVariableW(L"DBX_UI_LAG", nullptr, 0))
            {
                static winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer lag{ nullptr };
                struct Lag { double last = 0, start = 0, worst = 0, late = 0; int n = 0; };
                auto st = std::make_shared<Lag>();
                lag = g.window.DispatcherQueue().CreateTimer();
                lag.Interval(std::chrono::milliseconds(10));
                lag.Tick([st](auto&&, auto&&)
                    {
                        double now = NowMs();
                        if (st->last > 0)
                        {
                            double over = std::max(0.0, now - st->last - 10.0);
                            st->worst = std::max(st->worst, over);
                            st->late += over;
                            ++st->n;
                        }
                        else st->start = now;
                        st->last = now;
                        if (now - st->start >= 2000)
                        {
                            Log(L"ui lag: worst %.1f ms, late %.0f%% of %d ticks", st->worst, 100.0 * st->late / (now - st->start), st->n);
                            st->worst = st->late = 0; st->n = 0; st->start = now;
                        }
                    });
                lag.Start();
            }
            g.window.Closed([](auto&&, auto&&)
                {
                    if (g.switchTimer) g.switchTimer.Stop();
                    g.switchTimer = nullptr;
                    g_nextPage = nullptr;
                    g.changedMeanwhile = false;
                    g.movedNames = nullptr;
                    g_toldPage.clear();
                    if (g.findTimer) g.findTimer.Stop();
                    g.findTitle.clear();
                    if (g.placeTimer) g.placeTimer.Stop();
                    if (g.flashTimer) g.flashTimer.Stop();
                    g.flashEnd = nullptr;
                    ReleaseClips();
                    SettingsClosed();
                    g.window = nullptr; g.hwnd = nullptr; g.builtPage.clear(); g_sel = nullptr; g_sliders.clear(); g_colors.clear(); g_presets.clear(); TrimMemorySoon();
                    g.back.clear(); g.forward.clear();
                });
        }
    }

    namespace
    {
        struct Picker
        {
            mux::Window window{ nullptr };
            std::function<void(JsonObject)> send;
            double box = 0;
            std::wstring key, orig;
            bool done = false;
        };
        Picker gp;

        std::wstring Hex(winrt::Windows::UI::Color c)
        {
            wchar_t b[16]; swprintf_s(b, L"#%02X%02X%02X", c.R, c.G, c.B); return b;
        }

        void PickSend(const std::wstring& value, bool fin, bool cancel)
        {
            if (!gp.send) return;
            JsonObject o;
            o.SetNamedValue(L"scope", JsonValue::CreateStringValue(L"pick"));
            o.SetNamedValue(L"box", JsonValue::CreateNumberValue(gp.box));
            o.SetNamedValue(L"key", JsonValue::CreateStringValue(gp.key));
            o.SetNamedValue(L"value", JsonValue::CreateStringValue(value));
            o.SetNamedValue(L"final", JsonValue::CreateBooleanValue(fin));
            o.SetNamedValue(L"cancel", JsonValue::CreateBooleanValue(cancel));
            gp.send(o);
        }
    }

    void ShowColorPicker(JsonObject const& data, std::function<void(JsonObject)> send)
    {
        if (gp.window && !gp.done) { PickSend(gp.orig, true, true); gp.done = true; gp.window.Close(); }
        gp = Picker{};
        gp.send = std::move(send);
        gp.box = data.GetNamedNumber(L"box", 0);
        gp.key = data.GetNamedString(L"key", L"").c_str();
        gp.orig = data.GetNamedString(L"current", L"").c_str();
        std::wstring start = gp.orig.empty() ? std::wstring(data.GetNamedString(L"auto", L"#808080").c_str()) : gp.orig;
        auto esc = [](winrt::hstring const& s) { return Esc(std::wstring(s.c_str())); };
        std::wstring x = LR"(<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">
<Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="*"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
<Grid x:Name="TitleBar" Height="40" Background="Transparent"><StackPanel Orientation="Horizontal" Spacing="12" Margin="16,0,0,0" VerticalAlignment="Center">
<Image Source="ms-appx:///deskboxes.png" Width="16" Height="16"/><TextBlock Text=")" + esc(data.GetNamedString(L"title", L"")) + LR"(" Style="{StaticResource CaptionTextBlockStyle}" VerticalAlignment="Center"/></StackPanel></Grid>
<ColorPicker x:Name="Picker" Grid.Row="1" Margin="24,4,24,12" HorizontalAlignment="Center" ColorSpectrumShape="Ring" IsAlphaEnabled="False" IsMoreButtonVisible="False" IsColorChannelTextInputVisible="False" IsHexInputVisible="True" IsColorPreviewVisible="True" Color=")" + Esc(start) + LR"("/>
<Grid Grid.Row="2" Padding="24,16" ColumnSpacing="8" Background="{ThemeResource LayerOnMicaBaseAltFillColorDefaultBrush}" BorderBrush="{ThemeResource CardStrokeColorDefaultBrush}" BorderThickness="0,1,0,0">
<Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions>
<Button x:Name="Ok" Style="{StaticResource AccentButtonStyle}" HorizontalAlignment="Stretch" Content=")" + esc(data.GetNamedString(L"ok", L"OK")) + LR"("/>
<Button x:Name="Cancel" Grid.Column="1" HorizontalAlignment="Stretch" Content=")" + esc(data.GetNamedString(L"cancel", L"Cancel")) + LR"("/>
</Grid></Grid>)";
        mux::FrameworkElement root{ nullptr };
        if (!Guarded(L"color picker XAML", [&] { root = LoadXaml(x); })) { PickSend(gp.orig, true, true); gp.done = true; return; }
        gp.window = mux::Window();
        gp.window.SystemBackdrop(mux::Media::MicaBackdrop());
        gp.window.ExtendsContentIntoTitleBar(true);
        gp.window.Title(data.GetNamedString(L"title", L"Deskboxes"));
        gp.window.Content(root);
        gp.window.SetTitleBar(Find<mux::UIElement>(root, L"TitleBar"));
        auto aw = gp.window.AppWindow();
        HWND hwnd = winrt::Microsoft::UI::GetWindowFromWindowId(aw.Id());
        if (HICON ico = AppIcon())
            aw.SetIcon(winrt::Microsoft::UI::GetIconIdFromIcon(ico));
        if (auto op = aw.Presenter().try_as<winrt::Microsoft::UI::Windowing::OverlappedPresenter>())
        {
            op.IsResizable(false);
            op.IsMaximizable(false);
            op.IsMinimizable(false);
        }
        // Next to the pointer (where the menu was), kept on its monitor's work area.
        POINT pt{}; GetCursorPos(&pt);
        HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        MONITORINFO mi{ sizeof(mi) }; GetMonitorInfoW(mon, &mi);
        UINT dpi = GetDpiForWindow(hwnd); if (!dpi) dpi = 96;
        int w = MulDiv(380, dpi, 96), h = MulDiv(560, dpi, 96);
        auto& wa = mi.rcWork;
        // (A work area smaller than it: at its top left.)
        int left = std::max<int>(wa.left, std::min<int>(pt.x + 16, wa.right - w)), top = std::max<int>(wa.top, std::min<int>(pt.y - h / 3, wa.bottom - h));
        aw.MoveAndResize({ left, top, w, h });
        if (auto pk = Find<muxc::ColorPicker>(root, L"Picker"))
            pk.ColorChanged([](auto&&, muxc::ColorChangedEventArgs const& e) { if (!gp.done) PickSend(Hex(e.NewColor()), false, false); });
        if (auto b = Find<muxc::Button>(root, L"Ok"))
            b.Click([weakRoot = winrt::weak_ref<mux::FrameworkElement>(root)](auto&&, auto&&)
            {
                auto root = weakRoot.get();
                auto pk = root ? Find<muxc::ColorPicker>(root, L"Picker") : muxc::ColorPicker{ nullptr };
                if (pk && !gp.done) PickSend(Hex(pk.Color()), true, false);
                gp.done = true;
                if (gp.window) gp.window.Close();
            });
        if (auto b = Find<muxc::Button>(root, L"Cancel"))
            b.Click([](auto&&, auto&&)
            {
                if (!gp.done) PickSend(gp.orig, true, true);
                gp.done = true;
                if (gp.window) gp.window.Close();
            });
        root.KeyDown([](auto&&, mux::Input::KeyRoutedEventArgs const& e)
        {
            if (e.Key() == winrt::Windows::System::VirtualKey::Escape)
            {
                if (!gp.done) PickSend(gp.orig, true, true);
                gp.done = true;
                if (gp.window) gp.window.Close();
            }
        });
        gp.window.Closed([](auto&&, auto&&)
        {
            if (!gp.done) PickSend(gp.orig, true, true);
            gp.done = true;
            gp.window = nullptr;
            TrimMemorySoon();
        });
        gp.window.Activate();
        SetForegroundWindow(hwnd);
        Log(L"color picker opened for %s (box %g)", gp.key.c_str(), gp.box);
    }

    namespace
    {
        struct Dialog
        {
            mux::Window window{ nullptr };
            std::function<void(JsonObject)> send;
            double id = 0;
            bool text = false;
            bool done = false;
        };
        Dialog gd;

        void DialogSend(bool ok, const std::wstring& value)
        {
            if (gd.done || !gd.send) return;
            gd.done = true;
            JsonObject o;
            o.SetNamedValue(L"scope", JsonValue::CreateStringValue(L"dialog"));
            o.SetNamedValue(L"dialog", JsonValue::CreateNumberValue(gd.id));
            o.SetNamedValue(L"ok", JsonValue::CreateBooleanValue(ok));
            o.SetNamedValue(L"value", JsonValue::CreateStringValue(value));
            gd.send(o);
        }

        std::wstring Trimmed(std::wstring s)
        {
            while (!s.empty() && iswspace(s.back())) s.pop_back();
            size_t a = 0;
            while (a < s.size() && iswspace(s[a])) ++a;
            return s.substr(a);
        }

        // OK (a name field must not be empty) or Cancel: answered, closed.
        void DialogEnd(mux::FrameworkElement const& root, bool ok)
        {
            std::wstring v;
            if (auto f = Find<muxc::TextBox>(root, L"Field")) v = Trimmed(f.Text().c_str());
            if (ok && gd.text && v.empty()) return;
            DialogSend(ok, v);
            if (gd.window) gd.window.Close();
        }
    }

    void ShowDialog(JsonObject const& data, std::function<void(JsonObject)> send)
    {
        if (gd.window && !gd.done) { DialogSend(false, L""); gd.window.Close(); }
        gd = Dialog{};
        gd.send = std::move(send);
        gd.id = data.GetNamedNumber(L"dialog", 0);
        gd.text = data.GetNamedString(L"kind", L"confirm") == L"text";
        auto s = [&](const wchar_t* k) { return Esc(std::wstring(data.GetNamedString(k, L"").c_str())); };
        std::wstring body = s(L"body");
        // ContentDialog's look: the title (Subtitle), the text, the field; the buttons in a band
        // at the bottom. It comes in as ContentDialog does: fading in, from 1.05 times its size.
        std::wstring x = LR"(<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" x:Name="Root" Opacity="0" RenderTransformOrigin="0.5,0.5">
<Grid.RenderTransform><ScaleTransform x:Name="Sc" ScaleX="1.05" ScaleY="1.05"/></Grid.RenderTransform>
<Grid.Triggers><EventTrigger RoutedEvent="FrameworkElement.Loaded"><BeginStoryboard><Storyboard>
<DoubleAnimation Storyboard.TargetName="Root" Storyboard.TargetProperty="Opacity" To="1" Duration="0:0:0.167"/>
<DoubleAnimation Storyboard.TargetName="Sc" Storyboard.TargetProperty="ScaleX" To="1" Duration="0:0:0.35"><DoubleAnimation.EasingFunction><ExponentialEase EasingMode="EaseOut" Exponent="6"/></DoubleAnimation.EasingFunction></DoubleAnimation>
<DoubleAnimation Storyboard.TargetName="Sc" Storyboard.TargetProperty="ScaleY" To="1" Duration="0:0:0.35"><DoubleAnimation.EasingFunction><ExponentialEase EasingMode="EaseOut" Exponent="6"/></DoubleAnimation.EasingFunction></DoubleAnimation>
</Storyboard></BeginStoryboard></EventTrigger></Grid.Triggers>
<Grid.RowDefinitions><RowDefinition Height="*"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
<StackPanel x:Name="Content" Padding="24,24,24,24" Spacing="12">
<TextBlock Text=")" + s(L"title") + LR"(" Style="{StaticResource SubtitleTextBlockStyle}" TextWrapping="Wrap"/>)";
        if (!body.empty()) x += L"<TextBlock Text=\"" + body + L"\" TextWrapping=\"Wrap\"/>";
        if (gd.text) x += L"<TextBox x:Name=\"Field\" Text=\"" + s(L"value") + L"\" PlaceholderText=\"" + s(L"placeholder") + L"\" MaxLength=\"60\" Margin=\"0,4,0,0\"/>";
        x += LR"(</StackPanel>
<Grid x:Name="Band" Grid.Row="1" Padding="24" ColumnSpacing="8" Background="{ThemeResource LayerOnMicaBaseAltFillColorDefaultBrush}" BorderBrush="{ThemeResource CardStrokeColorDefaultBrush}" BorderThickness="0,1,0,0">
<Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions>)";
        // No cancel text: a message, with OK alone (on the right, as a ContentDialog's).
        if (s(L"cancel").empty())
            x += LR"(<Button x:Name="Ok" Grid.Column="1" Style="{StaticResource AccentButtonStyle}" HorizontalAlignment="Stretch" Content=")" + s(L"ok") + LR"("/>)";
        else
            x += LR"(<Button x:Name="Ok" Style="{StaticResource AccentButtonStyle}" HorizontalAlignment="Stretch" Content=")" + s(L"ok") + LR"("/>
<Button x:Name="Cancel" Grid.Column="1" HorizontalAlignment="Stretch" Content=")" + s(L"cancel") + LR"("/>)";
        x += LR"(</Grid></Grid>)";
        mux::FrameworkElement root{ nullptr };
        if (!Guarded(L"dialog XAML", [&] { root = LoadXaml(x); })) { DialogSend(false, L""); return; }
        gd.window = mux::Window();
        gd.window.SystemBackdrop(mux::Media::MicaBackdrop());
        gd.window.Title(data.GetNamedString(L"title", L"Deskboxes"));
        gd.window.Content(root);
        auto aw = gd.window.AppWindow();
        HWND hwnd = winrt::Microsoft::UI::GetWindowFromWindowId(aw.Id());
        if (HICON ico = AppIcon())
            aw.SetIcon(winrt::Microsoft::UI::GetIconIdFromIcon(ico));
        if (auto op = aw.Presenter().try_as<winrt::Microsoft::UI::Windowing::OverlappedPresenter>())
        {
            op.IsResizable(false);
            op.IsMaximizable(false);
            op.IsMinimizable(false);
            op.IsAlwaysOnTop(true);
            // No title bar, as a ContentDialog (the border and rounded corners stay).
            op.SetBorderAndTitleBar(true, false);
        }
        // (Without a caption Windows leaves the corners square: rounded, as a dialog's.)
        DWM_WINDOW_CORNER_PREFERENCE corner = DWMWCP_ROUND;
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner, sizeof(corner));
        // Centered on the pointer's monitor (where the menu was), as wide as a ContentDialog.
        POINT pt{}; GetCursorPos(&pt);
        HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        MONITORINFO mi{ sizeof(mi) }; GetMonitorInfoW(mon, &mi);
        UINT dpi = GetDpiForWindow(hwnd); if (!dpi) dpi = 96;
        auto& wa = mi.rcWork;
        auto place = [hwnd, wa, dpi](double hDip)
        {
            int w = MulDiv(440, dpi, 96), h = (int)std::ceil(hDip * dpi / 96.0);
            if (auto win = gd.window) win.AppWindow().MoveAndResize({ wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2, w, h });
        };
        place(gd.text ? 216 : (body.empty() ? 160 : 196));
        // Handlers hold the root weakly: a strong capture in an element's own handler (or a
        // child's) is a cycle that would keep each closed dialog's tree alive.
        winrt::weak_ref<mux::FrameworkElement> weakRoot{ root };
        // Its real height once laid out (the text wraps).
        root.Loaded([weakRoot, place](auto&&, auto&&)
        {
            auto root = weakRoot.get();
            if (!root) return;
            root.Measure({ 440, std::numeric_limits<float>::infinity() });
            double h = root.DesiredSize().Height;
            if (h > 60) place(h);
            if (auto f = Find<muxc::TextBox>(root, L"Field"))
            {
                f.Focus(mux::FocusState::Programmatic);
                f.SelectAll();
            }
            else if (auto b = Find<muxc::Button>(root, L"Ok")) b.Focus(mux::FocusState::Programmatic);
        });
        auto ok = Find<muxc::Button>(root, L"Ok");
        if (auto f = Find<muxc::TextBox>(root, L"Field"))
        {
            winrt::weak_ref<muxc::Button> weakOk{ ok };
            f.TextChanged([weakOk](auto&& s, auto&&) { auto t = s.template as<muxc::TextBox>(); if (auto ok = weakOk.get(); ok && t) ok.IsEnabled(!Trimmed(t.Text().c_str()).empty()); });
        }
        if (ok) ok.Click([weakRoot](auto&&, auto&&) { if (auto root = weakRoot.get()) DialogEnd(root, true); });
        if (auto b = Find<muxc::Button>(root, L"Cancel"))
            b.Click([weakRoot](auto&&, auto&&) { if (auto root = weakRoot.get()) DialogEnd(root, false); });
        root.KeyDown([weakRoot](auto&&, mux::Input::KeyRoutedEventArgs const& e)
        {
            auto root = weakRoot.get();
            if (!root) return;
            if (e.Key() == winrt::Windows::System::VirtualKey::Escape) { e.Handled(true); DialogEnd(root, false); }
            else if (e.Key() == winrt::Windows::System::VirtualKey::Enter)
            {
                // (Enter on Cancel is Cancel's own click.)
                auto focused = mux::Input::FocusManager::GetFocusedElement(root.XamlRoot()).try_as<muxc::Button>();
                if (focused && focused.Name() == L"Cancel") return;
                e.Handled(true);
                DialogEnd(root, true);
            }
        });
        gd.window.Closed([](auto&&, auto&&)
        {
            DialogSend(false, L"");
            gd.window = nullptr;
            TrimMemorySoon();
        });
        gd.window.Activate();
        SetForegroundWindow(hwnd);
        Log(L"dialog %g opened", gd.id);
    }

    void ShowSettings(JsonObject const& data, bool open, std::function<void(JsonObject)> send)
    {
        double t0 = NowMs();
        // A refresh leaves out the fixed texts (strings, color and category names, known folders):
        // the ones had so far stay. A new table (an open, another language) is read anew.
        bool newStrings = data.HasKey(L"strings");
        if (g.data)
        {
            for (auto key : { L"strings", L"colors", L"categories" })
                if (!data.HasKey(key) && g.data.HasKey(key)) data.SetNamedValue(key, g.data.GetNamedValue(key));
            auto fb = data.GetNamedObject(L"folderBoxes", JsonObject());
            auto oldFb = g.data.GetNamedObject(L"folderBoxes", JsonObject());
            if (data.HasKey(L"folderBoxes") && !fb.HasKey(L"known") && oldFb.HasKey(L"known")) fb.SetNamedValue(L"known", oldFb.GetNamedValue(L"known"));
        }
        if (newStrings || !g.data) g.strsOk = false;
        g.data = data;
        g.send = std::move(send);
        if (!g.window && !open) return;
        // Only the download went on: move the progress bar instead of building the page again
        // (a rebuild per percent would restart the ring and flicker).
        {
            // Most fields (including the language table) can be shared. The transport
            // request ID changes on every refresh and is unrelated to the visible page.
            JsonObject copy, update, status;
            // (Nor the fixed texts: another language changes the app's settings too.)
            for (auto const& field : data)
                if (field.Key() != L"id" && field.Key() != L"update" && field.Key() != L"strings" && field.Key() != L"colors" && field.Key() != L"categories")
                    copy.Insert(field.Key(), field.Value());
            auto original = data.GetNamedObject(L"update", JsonObject());
            for (auto const& field : original)
                if (field.Key() != L"status") update.Insert(field.Key(), field.Value());
            auto st = original.GetNamedObject(L"status", JsonObject());
            double progress = st.GetNamedNumber(L"progress", 0);
            for (auto const& field : st)
                if (field.Key() != L"progress") status.Insert(field.Key(), field.Value());
            update.SetNamedValue(L"status", status);
            copy.SetNamedValue(L"update", update);
            std::wstring sig = copy.Stringify().c_str();
            bool same = !open && g.window && sig == g.lastSig;
            if (!same && !open && g.window && Timing())
            {
                size_t at = 0;
                while (at < sig.size() && at < g.lastSig.size() && sig[at] == g.lastSig[at]) ++at;
                size_t from = at > 60 ? at - 60 : 0;
                Log(L"settings: refresh differs at %zu: was \"%.140s\" now \"%.140s\"", at, g.lastSig.substr(std::min(from, g.lastSig.size())).c_str(), sig.substr(from).c_str());
            }
            g.lastSig = sig;
            if (same)
            {
                auto root = g.window.Content().try_as<mux::FrameworkElement>();
                // A page put in by a page switch is a XAML document of its own (its own names).
                if (auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr })
                    if (auto pg = nav.Content().try_as<mux::FrameworkElement>(); pg && Find<muxc::ProgressBar>(pg, L"UpdBar")) root = pg;
                if (root)
                {
                    double pct = std::round(progress * 100.0);
                    if (auto bar = Find<muxc::ProgressBar>(root, L"UpdBar"))
                    {
                        bar.IsIndeterminate(pct <= 0);
                        bar.Value(pct);
                    }
                    if (auto t = Find<muxc::TextBlock>(root, L"UpdPct")) t.Text(Num(pct) + L"%");
                }
                return;
            }
        }
        bool fresh = !g.window;
        if (fresh) MakeWindow();
        if (open)
        {
            // Opened for a page (Sorting rules...) or a box (its group in Boxes).
            if (data.HasKey(L"page") && data.GetNamedValue(L"page").ValueType() == JsonValueType::String)
            {
                std::wstring to = data.GetNamedString(L"page").c_str();
                if (!fresh) NoteVisit(to);
                g.page = to;
            }
            if (data.HasKey(L"focusBox") && data.GetNamedValue(L"focusBox").ValueType() == JsonValueType::Number)
            {
                long long id = (long long)data.GetNamedNumber(L"focusBox");
                g.focusExp = L"Box" + std::to_wstring(id) + L"Exp";
                g.expanded.insert(id);
                g.page = L"boxes";
            }
            // A widget's "Customize": its group; a calendar day's "Add event": the new event, on that day.
            auto wd = data.GetNamedObject(L"widgets", JsonObject());
            if (wd.HasKey(L"focus") && wd.GetNamedValue(L"focus").ValueType() == JsonValueType::Number)
            {
                long long id = (long long)wd.GetNamedNumber(L"focus");
                g.wexpanded.insert(id);
                g.focusExp = L"W" + std::to_wstring(id) + L"Exp";
                g.page = L"widgets";
            }
            if (wd.HasKey(L"eventDate") && wd.GetNamedValue(L"eventDate").ValueType() == JsonValueType::String)
            {
                g.eventDate = wd.GetNamedString(L"eventDate").c_str();
                g.focusExp = L"CalAdd";
                g.page = L"widgets";
            }
        }
        auto title = g.data.GetNamedObject(L"strings", JsonObject()).GetNamedString(L"title", L"Deskboxes");
        g.window.Title(title);
        // A page is on its way in: brought up to this data once it is there (a whole new window's
        // content now was replaced by that page, made from the data before).
        if (!fresh && !open && g.switchTimer && g.switchTimer.IsRunning()) { g.changedMeanwhile = true; return; }
        // Already showing this page in this language: updated where it is (see Refresh).
        if (!fresh && !open && g.page == g.builtPage &&
            (!newStrings || g.stringsSig == std::wstring(g.data.GetNamedObject(L"strings", JsonObject()).Stringify().c_str())) && Refresh())
            return;
        Build();
        if (fresh && !g.window.Content())
        {
            // The page could not be made (logged): Home, rather than an empty window.
            Log(L"settings: page %s could not be shown; Home instead", g.page.c_str());
            g.page = L"home";
            g.focusExp.clear();
            Build();
            if (!g.window.Content()) { g.window.Close(); return; }
        }
        if (open)
        {
            g.window.Activate();
            if (IsIconic(g.hwnd)) ShowWindow(g.hwnd, SW_RESTORE);
            SetForegroundWindow(g.hwnd);
            TimeOpen(t0);
        }
        Log(L"settings %s (%u boxes) in %.0f ms", fresh ? L"opened" : L"refreshed", g.data.GetNamedArray(L"boxes", JsonArray()).Size(), NowMs() - t0);
    }

    void ShowPlaces(JsonObject const& data)
    {
        if (!g.window) return;
        // (An answer to words typed before the last ones: the next answer is the one to show.)
        double id = data.GetNamedNumber(L"box", 0);
        if (id != g.placeFor || std::wstring(data.GetNamedString(L"query", L"").c_str()) != g.placeText) return;
        auto root = g.window.Content().try_as<mux::FrameworkElement>();
        auto nav = root ? Find<muxc::NavigationView>(root, L"Nav") : muxc::NavigationView{ nullptr };
        auto page = nav ? nav.Content().try_as<mux::FrameworkElement>() : mux::FrameworkElement{ nullptr };
        auto box = page ? Find<muxc::AutoSuggestBox>(page, L"W" + std::to_wstring((long long)id) + L"Place") : muxc::AutoSuggestBox{ nullptr };
        if (!box) return;
        g.placeList.clear();
        auto items = winrt::single_threaded_vector<winrt::Windows::Foundation::IInspectable>();
        for (auto const& v : data.GetNamedArray(L"list", JsonArray()))
        {
            auto o = v.GetObject();
            std::wstring name = o.GetNamedString(L"name", L"").c_str(), area = o.GetNamedString(L"area", L"").c_str();
            g.placeList.push_back(area.empty() ? name : name + L", " + area);
            items.Append(winrt::box_value(winrt::hstring(g.placeList.back())));
        }
        if (g.placeList.empty()) items.Append(winrt::box_value(winrt::hstring(Unesc(Str(L"wPlaceNone")))));
        box.ItemsSource(items);
        box.IsSuggestionListOpen(true);
    }

    bool HostWindowsOpen() { return g.window || gp.window || gd.window; }
}
