// The menu of the design "Glass": rows, submenus and keys of its own, nothing of Windows' menu. Part of MenuView.cpp
// (inside its namespace, after what it calls): the entries, their icons and what they do are the same there.

// One row, or a line between two sections.
struct GlassRow
{
    std::wstring text, accel, key, id;
    bool line = false, enabled = true, checked = false, sub = false;
    MenuEntry* e = nullptr;                      // whose submenu it opens
    std::function<muxc::IconElement()> icon;     // none: no icon
    std::function<void()> act;

    muxc::Button el{ nullptr };
    muxc::Border mark{ nullptr };
    muxc::Border glow{ nullptr };                // light on the mark, where the pointer is
    std::vector<muxc::TextBlock> words;          // its text, its shortcut
    std::vector<mux::Shapes::Path> signs;        // its check mark, its chevron
    muxc::Viewbox picture{ nullptr };
};

// What all rows have in common.
struct GlassMeasures
{
    double row = 24, radius = 8, size = 13, inset = 5, corner = 13, line = 11;
    mux::Media::FontFamily font{ nullptr };
    mux::Media::Brush text{ nullptr }, sub{ nullptr }, off{ nullptr }, mark{ nullptr }, on{ nullptr }, rule{ nullptr };
};

static GlassMeasures MeasuresNow()
{
    auto& L = g_look;
    GlassMeasures m;
    const std::wstring& font = dbx::GlassFont();
    auto or_ = [](mux::Media::Brush const& b, winrt::Windows::UI::Color c) { return b ? b : mux::Media::Brush(mux::Media::SolidColorBrush(c)); };
    m.row = ListItemHeight();
    m.inset = 1.0 + (std::max)(0.0, L.padding);
    if (L.itemRadius >= 0) m.radius = (std::min)(L.itemRadius, m.row / 2);
    if (L.radius >= 0) m.corner = L.radius;
    if (L.fontSize > 0) m.size = L.fontSize;
    m.font = mux::Media::FontFamily(L.font.empty() ? font : L.font);
    m.text = or_(L.Of(L"text"), { 255, 255, 255, 255 });
    m.sub = or_(L.Of(L"subtext"), { 0x99, 255, 255, 255 });
    m.off = or_(L.Of(L"disabled"), { 0x55, 255, 255, 255 });
    const auto accent = winrt::Windows::UI::ViewManagement::UISettings().GetColorValue(winrt::Windows::UI::ViewManagement::UIColorType::Accent);
    m.mark = or_(L.Of(L"hover"), accent);
    m.on = L.Of(L"hover") ? or_(L.Of(L"hoverText", L"text"), { 255, 255, 255, 255 }) : or_(L.Of(L"hoverText"), dbx::InkOn(accent));
    m.rule = or_(L.Of(L"separator"), { 0x2E, 255, 255, 255 });
    return m;
}

// A list of rows on its glass, and how large it is (DIPs).
struct GlassSheet
{
    muxc::Grid root{ nullptr };
    muxc::StackPanel list{ nullptr };
    muxc::ScrollViewer scroll{ nullptr };
    double w = 0, h = 0;
};

static mux::Shapes::Path GlassSign(std::initializer_list<winrt::Windows::Foundation::Point> points, double w, double h, double thick, mux::Media::Brush const& ink)
{
    mux::Media::PathFigure fig;
    fig.IsClosed(false);
    bool first = true;
    for (auto p : points)
    {
        if (first) fig.StartPoint(p);
        else { mux::Media::LineSegment l; l.Point(p); fig.Segments().Append(l); }
        first = false;
    }
    mux::Media::PathGeometry g;
    g.Figures().Append(fig);
    mux::Shapes::Path p;
    p.Data(g);
    p.Width(w);
    p.Height(h);
    p.Stroke(ink);
    p.StrokeThickness(thick);
    p.StrokeStartLineCap(mux::Media::PenLineCap::Round);
    p.StrokeEndLineCap(mux::Media::PenLineCap::Round);
    p.StrokeLineJoin(mux::Media::PenLineJoin::Round);
    p.VerticalAlignment(mux::VerticalAlignment::Center);
    p.IsHitTestVisible(false);
    return p;
}

static void MarkRow(GlassRow& r, GlassMeasures const& m, bool on)
{
    if (!r.mark) return;
    auto ink = on ? m.on : r.enabled ? m.text : m.off;
    r.mark.Background(on ? m.mark : nullptr);
    if (!on) r.glow.Opacity(0);
    for (size_t i = 0; i < r.words.size(); i++) r.words[i].Foreground(i == 0 || on ? ink : r.enabled ? m.sub : m.off);
    for (auto& s : r.signs) s.Stroke(ink);
    if (r.picture)
        if (auto i = r.picture.Child().try_as<muxc::IconElement>()) i.Foreground(ink);
}

// The marked row is lit where the pointer is on it (`x`: from the left of the list, DIPs).
static void LightRow(GlassRow& r, GlassMeasures const& m, double x)
{
    if (!r.glow || !r.enabled) return;
    mux::Media::RadialGradientBrush light;
    light.MappingMode(mux::Media::BrushMappingMode::Absolute);
    const winrt::Windows::Foundation::Point at{ (float)(x - m.inset), (float)(m.row / 2) };
    light.Center(at);
    light.GradientOrigin(at);
    light.RadiusX(44);
    light.RadiusY(m.row * 0.9);
    for (auto [a, to] : { std::pair<int, double>{ 0x59, 0.0 }, { 0x2B, 0.45 }, { 0x00, 1.0 } })
    {
        mux::Media::GradientStop s;
        s.Color({ (uint8_t)a, 255, 255, 255 });
        s.Offset(to);
        light.GradientStops().Append(s);
    }
    r.glow.Background(light);
    r.glow.Opacity(1);
}

static GlassSheet MakeSheet(std::vector<GlassRow>& rows, GlassMeasures const& m, double maxHeight)
{
    GlassSheet s;
    // A check mark has its column in a menu with one in it; icons in a section with one in it.
    bool checks = false;
    for (auto& r : rows) checks |= r.checked;
    const double left = checks ? 19 : 10;
    std::vector<bool> pictures(rows.size());
    for (size_t a = 0; a < rows.size();)
    {
        size_t b = a;
        bool any = false;
        for (; b < rows.size() && !rows[b].line; b++) any |= !!rows[b].icon;
        for (size_t i = a; i < b; i++) pictures[i] = any;
        a = b + 1;
    }
    s.list = muxc::StackPanel();
    s.list.Padding(mux::ThicknessHelper::FromLengths(0, m.inset, 0, m.inset));
    s.h = 2 * m.inset;
    double text = 0, right = 0;
    for (size_t i = 0; i < rows.size(); i++)
    {
        auto& r = rows[i];
        if (r.line)
        {
            mux::Shapes::Rectangle rule;
            rule.Height(1);
            rule.Fill(m.rule);
            rule.Margin(mux::ThicknessHelper::FromLengths(m.inset + 10, (m.line - 1) / 2, m.inset + 10, (m.line - 1) / 2));
            s.list.Children().Append(rule);
            s.h += m.line;
            continue;
        }
        auto words = [&](std::wstring const& t, mux::Media::Brush const& ink)
        {
            muxc::TextBlock b;
            b.Text(t);
            b.FontFamily(m.font);
            b.FontSize(m.size);
            b.FontWeight(winrt::Microsoft::UI::Text::FontWeights::Medium());
            b.Foreground(ink);
            b.VerticalAlignment(mux::VerticalAlignment::Center);
            b.IsHitTestVisible(false);
            b.Measure({ 4000, 4000 });
            r.words.push_back(b);
            return b;
        };
        muxc::Grid face;
        face.Height(m.row);
        face.Background(mux::Media::SolidColorBrush(winrt::Windows::UI::Color{ 0, 0, 0, 0 }));
        r.mark = muxc::Border();
        r.mark.Margin(mux::ThicknessHelper::FromLengths(m.inset, 0, m.inset, 0));
        r.mark.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius(m.radius));
        r.mark.IsHitTestVisible(false);
        face.Children().Append(r.mark);
        r.glow = muxc::Border();
        r.glow.Margin(r.mark.Margin());
        r.glow.CornerRadius(r.mark.CornerRadius());
        r.glow.IsHitTestVisible(false);
        r.glow.Opacity(0);
        face.Children().Append(r.glow);
        double x = m.inset + left;
        if (r.checked)
        {
            auto c = GlassSign({ { 0.9f, 5.1f }, { 3.5f, 8.2f }, { 8.2f, 0.9f } }, 9, 9, 1.7, m.text);
            c.HorizontalAlignment(mux::HorizontalAlignment::Left);
            c.Margin(mux::ThicknessHelper::FromLengths(m.inset + 6, 0, 0, 0));
            face.Children().Append(c);
            r.signs.push_back(c);
        }
        if (pictures[i])
        {
            if (auto ic = r.icon ? r.icon() : nullptr)
            {
                r.picture = muxc::Viewbox();
                r.picture.Width(15);
                r.picture.Height(15);
                r.picture.Child(ic);
                r.picture.HorizontalAlignment(mux::HorizontalAlignment::Left);
                r.picture.VerticalAlignment(mux::VerticalAlignment::Center);
                r.picture.Margin(mux::ThicknessHelper::FromLengths(x, 0, 0, 0));
                r.picture.IsHitTestVisible(false);
                face.Children().Append(r.picture);
            }
            x += 22;
        }
        auto t = words(r.text, m.text);
        t.HorizontalAlignment(mux::HorizontalAlignment::Left);
        t.Margin(mux::ThicknessHelper::FromLengths(x, 0, 0, 0));
        face.Children().Append(t);
        text = (std::max)(text, x + t.DesiredSize().Width);
        if (r.sub)
        {
            auto c = GlassSign({ { 0.9f, 0.9f }, { 4.5f, 4.5f }, { 0.9f, 8.1f } }, 6, 9, 1.6, m.text);
            c.HorizontalAlignment(mux::HorizontalAlignment::Right);
            c.Margin(mux::ThicknessHelper::FromLengths(0, 0, m.inset + 9, 0));
            face.Children().Append(c);
            r.signs.push_back(c);
            right = (std::max)(right, 18.0 + 6);
        }
        else if (!r.accel.empty())
        {
            auto k = words(r.accel, m.sub);
            k.HorizontalAlignment(mux::HorizontalAlignment::Right);
            k.Margin(mux::ThicknessHelper::FromLengths(0, 0, m.inset + 10, 0));
            face.Children().Append(k);
            right = (std::max)(right, 26.0 + k.DesiredSize().Width);
        }
        r.el = muxc::Button();
        r.el.Content(face);
        r.el.Padding({});
        r.el.BorderThickness({});
        r.el.MinHeight(0);
        r.el.MinWidth(0);
        r.el.CornerRadius({});
        r.el.HorizontalAlignment(mux::HorizontalAlignment::Stretch);
        r.el.HorizontalContentAlignment(mux::HorizontalAlignment::Stretch);
        r.el.UseSystemFocusVisuals(false);
        r.el.IsEnabled(r.enabled);
        mux::Automation::AutomationProperties::SetName(r.el, r.text);
        mux::Automation::AutomationProperties::SetAutomationControlType(r.el, mux::Automation::Peers::AutomationControlType::MenuItem);
        if (!r.id.empty()) mux::Automation::AutomationProperties::SetAutomationId(r.el, r.id);
        if (!r.accel.empty()) mux::Automation::AutomationProperties::SetAcceleratorKey(r.el, r.accel);
        if (!r.key.empty()) mux::Automation::AutomationProperties::SetAccessKey(r.el, r.key);
        if (r.checked) mux::Automation::AutomationProperties::SetItemStatus(r.el, L"\u2713");
        MarkRow(r, m, false);
        s.list.Children().Append(r.el);
        s.h += m.row;
    }
    s.w = std::ceil(text + right + m.inset + 10);
    s.h = (std::min)(s.h, maxHeight);
    s.root = muxc::Grid();
    // (The buttons are only there to be pressed: they show nothing of their own.)
    auto none = mux::Media::SolidColorBrush(winrt::Windows::UI::Color{ 0, 0, 0, 0 });
    for (auto k : { L"ButtonBackground", L"ButtonBackgroundPointerOver", L"ButtonBackgroundPressed", L"ButtonBackgroundDisabled", L"ButtonBorderBrush", L"ButtonBorderBrushPointerOver", L"ButtonBorderBrushPressed", L"ButtonBorderBrushDisabled" })
        s.root.Resources().Insert(winrt::box_value(k), none);
    auto round = mux::CornerRadiusHelper::FromUniformRadius(m.corner);
    // ThemeShadow cuts its hole to the shape of the root that casts it.
    s.root.CornerRadius(round);
    if (auto bg = LookBackground(); g_look.glass.any)
    {
        muxc::SystemBackdropElement glass;
        // The backdrop clip has hard edges. Leave room for the brush's
        // antialiased edge, retaining a round clip if the mask is unavailable.
        glass.CornerRadius(mux::CornerRadiusHelper::FromUniformRadius((std::max)(m.corner - 3.0, 0.0)));
        auto look = g_look.glass;
        look.radius = m.corner;
        look.width = s.w;
        look.height = s.h;
        glass.SystemBackdrop(winrt::make<MenuGlass>(look).as<mux::Media::SystemBackdrop>());
        s.root.Children().Append(glass);
        muxc::Border tint;
        tint.CornerRadius(round);
        tint.Background(bg);
        s.root.Children().Append(tint);
    }
    s.scroll = muxc::ScrollViewer();
    s.scroll.VerticalScrollBarVisibility(muxc::ScrollBarVisibility::Hidden);
    s.scroll.HorizontalScrollMode(muxc::ScrollMode::Disabled);
    s.scroll.IsTabStop(false);
    s.scroll.Content(s.list);
    s.root.Children().Append(s.scroll);
    if (auto rim = g_look.Of(L"border"); rim && g_look.border != 0)
    {
        muxc::Border edge;
        edge.CornerRadius(round);
        edge.BorderThickness(mux::ThicknessHelper::FromUniformLength(g_look.border > 0 ? g_look.border : 1));
        edge.BorderBrush(rim);
        edge.IsHitTestVisible(false);
        s.root.Children().Append(edge);
    }
    s.root.Width(s.w);
    s.root.Height(s.h);
    return s;
}

// ---- the open menu -----------------------------------------------------------------------
static std::vector<GlassRow> GlassRows(std::vector<MenuEntry>& entries);
static std::vector<GlassRow> GlassSub(MenuEntry* e);

struct GlassMenu : std::enable_shared_from_this<GlassMenu>
{
    struct Level
    {
        muxc::Primitives::Popup popup{ nullptr };
        GlassSheet sheet;
        std::vector<GlassRow> rows;
        int at = -1;      // the marked row
        int from = -1;    // the row of the level before that opened it
        RECT px{};        // on the screen
        bool left = false;
    };
    std::vector<std::shared_ptr<Level>> levels;
    GlassMeasures m = MeasuresNow();
    mux::XamlRoot xaml{ nullptr };
    winrt::Microsoft::UI::Dispatching::DispatcherQueueTimer wait{ nullptr };
    POINT origin{};       // where (0, 0) of the window is
    double scale = 1;
    RECT work{};
    POINT apex{};         // where the pointer was last on the row whose submenu is open
    int next = -1;        // the row it is on now, while it is on its way to that submenu
    size_t nextOf = 0;
    std::map<MenuEntry*, std::vector<GlassRow>> ready; // what is in submenus, asked for ahead
    std::wstring typed;
    double typedAt = 0;

    int Next(Level const& l, int from, int step) const
    {
        const int n = (int)l.rows.size();
        for (int k = 1; k <= n; k++)
        {
            int i = ((from < 0 && step < 0 ? n : from) + step * k % n + n * 2) % n;
            if (!l.rows[i].line && l.rows[i].enabled) return i;
        }
        return -1;
    }

    void Mark(size_t level, int i, bool keys = false)
    {
        auto& l = *levels[level];
        if (l.at != i)
        {
            if (l.at >= 0) MarkRow(l.rows[l.at], m, false);
            l.at = i;
            if (i >= 0) MarkRow(l.rows[i], m, true);
        }
        if (i >= 0 && keys)
        {
            l.rows[i].el.Focus(mux::FocusState::Keyboard);
            l.rows[i].el.StartBringIntoView();
        }
    }

    void Drop(size_t keep)
    {
        while (levels.size() > keep)
        {
            auto l = levels.back();
            levels.pop_back();
            l->popup.IsOpen(false);
            l->popup.Child(nullptr);
        }
    }

    // The pointer is on its way to the open submenu of `level`: between where it left its row and the two near corners.
    // (Only there does it cross other rows without changing anything.)
    bool Aims(size_t level) const
    {
        if (levels.size() <= level + 1) return false;
        POINT p{};
        GetCursorPos(&p);
        auto const& s = *levels[level + 1];
        const LONG x = s.left ? s.px.right : s.px.left, off = (LONG)std::lround(6 * scale);
        const POINT a = apex, b{ x, s.px.top - off }, c{ x, s.px.bottom + off };
        if (s.left ? p.x >= a.x : p.x <= a.x) return false;
        auto side = [](POINT p, POINT q, POINT r) { return (long long)(q.x - p.x) * (r.y - p.y) - (long long)(q.y - p.y) * (r.x - p.x); };
        const auto u = side(a, b, p), v = side(b, c, p), w = side(c, a, p);
        return (u >= 0 && v >= 0 && w >= 0) || (u <= 0 && v <= 0 && w <= 0);
    }

    void Later(int ms, void (GlassMenu::*what)())
    {
        if (!wait)
        {
            wait = winrt::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread().CreateTimer();
            wait.IsRepeating(false);
        }
        wait.Stop();
        if (token) wait.Tick(token);
        wait.Interval(std::chrono::milliseconds(ms));
        token = wait.Tick([w = weak_from_this(), what](auto&&, auto&&) { if (auto g = w.lock()) Guarded(L"glass menu: a submenu", [&] { ((*g).*what)(); }); });
        wait.Start();
    }

    // The row the pointer is on is the marked one, and only its submenu is open.
    void Settle()
    {
        const size_t level = nextOf;
        const int i = next;
        if (wait) wait.Stop();
        next = -1;
        if (level >= levels.size()) return;
        Mark(level, i);
        if (levels.size() > level + 1 && levels[level + 1]->from != i) Drop(level + 1);
        if (i >= 0 && levels[level]->rows[i].sub) { nextOf = level; toOpen = i; Later(180, &GlassMenu::OpenMarked); }
    }
    int toOpen = -1;
    void OpenMarked() { if (nextOf < levels.size() && levels[nextOf]->at == toOpen) OpenSub(nextOf, toOpen, false); }

    void Point(size_t level, int i)
    {
        if (level >= levels.size()) return;
        for (size_t k = 0; k < level; k++) Mark(k, levels[k + 1]->from);
        if (!levels[level]->rows[i].enabled) i = -1;
        next = i;
        nextOf = level;
        if (i >= 0 && levels.size() > level + 1 && levels[level + 1]->from == i) { if (wait) wait.Stop(); next = -1; Mark(level, i); return; }
        // (It rests on the way: then this is the row that is meant.)
        if (Aims(level)) Later(110, &GlassMenu::Settle);
        else Settle();
    }

    void Moved()
    {
        const size_t last = levels.size();
        if (last > 1)
        {
            // (On the row that opened it.)
            auto const& parent = *levels[last - 2];
            POINT p{};
            GetCursorPos(&p);
            double top = parent.px.top + (m.inset - parent.sheet.scroll.VerticalOffset()) * scale;
            for (int k = 0; k < levels[last - 1]->from; k++) top += (parent.rows[k].line ? m.line : m.row) * scale;
            if (PtInRect(&parent.px, p) && p.y >= top && p.y < top + m.row * scale) apex = p;
        }
        if (next < 0) return;
        if (Aims(nextOf)) Later(110, &GlassMenu::Settle);
        else Settle();
    }
    winrt::event_token token{};

    void OpenSub(size_t level, int i, bool keys)
    {
        if (levels.size() > level + 1 && levels[level + 1]->from == i) { if (keys) Mark(level + 1, Next(*levels[level + 1], -1, 1), true); return; }
        Drop(level + 1);
        auto parent = levels[level];
        auto e = parent->rows[i].e;
        auto rows = ready.contains(e) ? ready[e] : GlassSub(e);
        if (rows.empty()) return;
        double top = m.inset - parent->sheet.scroll.VerticalOffset();
        for (int k = 0; k < i; k++) top += parent->rows[k].line ? m.line : m.row;
        auto px = [&](double v) { return (LONG)std::lround(v * scale); };
        // Its first row beside the one that opens it, its edge just over that menu's.
        Open(std::move(rows), { parent->px.right - px(2), parent->px.top + px(top - m.inset) }, { parent->px.left + px(2), 0 }, i, true);
        if (keys && levels.size() > level + 1) Mark(level + 1, Next(*levels[level + 1], -1, 1), true);
    }

    void Act(size_t level, int i)
    {
        if (level >= levels.size() || i < 0 || !levels[level]->rows[i].enabled) return;
        if (levels[level]->rows[i].sub) { Mark(level, i); OpenSub(level, i, false); return; }
        if (auto a = levels[level]->rows[i].act) { a(); }
    }

    bool Key(winrt::Windows::System::VirtualKey k)
    {
        using V = winrt::Windows::System::VirtualKey;
        const size_t last = levels.size() - 1;
        // (The keys go to the menu that has a marked row: a submenu opened by the pointer has none yet.)
        const size_t on = last > 0 && levels[last]->at < 0 ? last - 1 : last;
        auto& l = *levels[on];
        if (wait) wait.Stop();
        switch (k)
        {
        case V::Down: Drop(on + 1); Mark(on, Next(l, l.at, 1), true); return true;
        case V::Up: Drop(on + 1); Mark(on, Next(l, l.at, -1), true); return true;
        case V::Home: Drop(on + 1); Mark(on, Next(l, -1, 1), true); return true;
        case V::End: Drop(on + 1); Mark(on, Next(l, -1, -1), true); return true;
        case V::Right: if (l.at >= 0 && l.rows[l.at].sub) OpenSub(on, l.at, true); return true;
        case V::Left: if (on > 0) { const int i = l.from; Drop(on); Mark(on - 1, i, true); } return true;
        case V::Enter: case V::Space:
            if (l.at >= 0) { if (l.rows[l.at].sub) OpenSub(on, l.at, true); else Act(on, l.at); }
            return true;
        case V::Escape: DismissSoon(); return true;
        default: return false;
        }
    }

    // A letter: the entry whose access key that is, else the next one that begins with what was typed.
    void Typed(wchar_t c)
    {
        if (c <= L' ') return;
        const size_t on = levels.size() > 1 && levels.back()->at < 0 ? levels.size() - 2 : levels.size() - 1;
        auto& l = *levels[on];
        const auto up = Lower(std::wstring(1, c));
        std::vector<int> hit;
        for (int i = 0; i < (int)l.rows.size(); i++)
            if (!l.rows[i].line && l.rows[i].enabled && !l.rows[i].key.empty() && Lower(l.rows[i].key.substr(0, 1)) == up) hit.push_back(i);
        if (hit.size() == 1) { Mark(on, hit[0], true); if (l.rows[hit[0]].sub) OpenSub(on, hit[0], true); else Act(on, hit[0]); return; }
        if (NowMs() - typedAt > 900) typed.clear();
        typedAt = NowMs();
        typed += up;
        for (int k = 1; k <= (int)l.rows.size(); k++)
        {
            const int i = ((std::max)(l.at, 0) + k - (typed.size() > 1 ? 1 : 0)) % (int)l.rows.size();
            if (!l.rows[i].line && l.rows[i].enabled && Lower(l.rows[i].text).starts_with(typed)) { Drop(on + 1); Mark(on, i, true); return; }
        }
    }

    // A list with its left top at `at` (px of the screen); where there is no room on that side its right edge goes to
    // `other.x`. The first list opens upward when there is more room there.
    void Open(std::vector<GlassRow> rows, POINT at, POINT other, int from, bool below)
    {
        auto l = std::make_shared<Level>();
        l->rows = std::move(rows);
        l->from = from;
        const LONG edge = std::lround(6 * scale), room = work.bottom - work.top - 2 * edge;
        l->sheet = MakeSheet(l->rows, m, room / scale);
        auto& s = l->sheet;
        const size_t level = levels.size();
        LONG w = std::lround(s.w * scale), h = std::lround(s.h * scale);
        LONG x = at.x, y = at.y;
        if (x + w > work.right) { x = other.x - w; l->left = true; }
        x = (std::max)(work.left, (std::min)(x, work.right - w));
        if (y + h > work.bottom - edge) y = below || at.y - h < work.top + edge ? work.bottom - edge - h : at.y - h;
        y = (std::max)(work.top + (y < at.y ? edge : 0), y);
        s.root.Height(h / scale);
        l->px = { x, y, x + w, y + h };
        if (g_look.dark >= 0) s.root.RequestedTheme(g_look.dark ? mux::ElementTheme::Dark : mux::ElementTheme::Light);
        if (g_look.shadow)
        {
            s.root.Shadow(mux::Media::ThemeShadow());
            s.root.Translation({ 0, 0, 32 });
        }
        auto w_ = weak_from_this();
        auto safe = [w_](auto f) { return [w_, f](auto&& a, auto&& b) { if (auto g = w_.lock()) Guarded(L"glass menu", [&] { f(*g, a, b); }); }; };
        s.root.PointerMoved(safe([level](GlassMenu& g, auto&&, mux::Input::PointerRoutedEventArgs const& e)
        {
            g.Moved();
            if (level < g.levels.size())
                if (auto& l = *g.levels[level]; l.at >= 0) LightRow(l.rows[l.at], g.m, e.GetCurrentPoint(l.sheet.root).Position().X);
        }));
        s.root.PointerExited(safe([level](GlassMenu& g, auto&&, auto&&)
        {
            // (Out of the menu: nothing is marked. What leads to an open submenu stays.)
            if (g.levels.size() == level + 1) { if (g.wait) g.wait.Stop(); g.next = -1; g.Mark(level, -1); }
        }));
        s.root.PreviewKeyDown(safe([](GlassMenu& g, auto&&, mux::Input::KeyRoutedEventArgs const& e) { if (g.Key(e.Key())) e.Handled(true); }));
        s.root.CharacterReceived(safe([](GlassMenu& g, auto&&, mux::Input::CharacterReceivedRoutedEventArgs const& e) { g.Typed(e.Character()); }));
        for (int i = 0; i < (int)l->rows.size(); i++)
        {
            auto& r = l->rows[i];
            if (r.line) continue;
            // (`PointerEntered` first: `TrackPointer` tells what a click that never comes would do.)
            r.el.PointerEntered(safe([level, i](GlassMenu& g, auto&&, auto&&) { g.Point(level, i); }));
            r.el.Click(safe([level, i](GlassMenu& g, auto&&, auto&&) { g.Act(level, i); }));
            if (r.act) TrackPointer(r.el, r.act);
        }
        l->popup = muxc::Primitives::Popup();
        l->popup.XamlRoot(xaml);
        l->popup.ShouldConstrainToRootBounds(false);
        l->popup.HorizontalOffset((x - origin.x) / scale);
        l->popup.VerticalOffset((y - origin.y) / scale);
        l->popup.Child(s.root);
        levels.push_back(l);
        l->popup.IsOpen(true);
    }

    // What is in the submenus of the first list, one after another while nothing else is to do: each is there at once
    // then. (Shell handlers take up to 0.1 s for one.)
    void Prepare(size_t from = 0)
    {
        if (levels.empty()) return;
        auto& rows = levels[0]->rows;
        while (from < rows.size() && (!rows[from].sub || !rows[from].enabled)) from++;
        if (from >= rows.size()) return;
        winrt::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread().TryEnqueue(winrt::Microsoft::UI::Dispatching::DispatcherQueuePriority::Low, [w = weak_from_this(), from]
        {
            auto g = w.lock();
            if (!g || g->levels.empty()) return;
            auto e = g->levels[0]->rows[from].e;
            const double t0 = NowMs();
            if (e && !g->ready.contains(e)) Guarded(L"glass menu: what is in a submenu", [&] { g->ready[e] = GlassSub(e); });
            if (NowMs() - t0 > 30) Log(L"glass menu: %s took %.0f ms to fill", e ? e->id.c_str() : L"", NowMs() - t0);
            g->Prepare(from + 1);
        });
    }

    // The chosen row blinks, then it is all gone.
    void Blink(std::function<void()> then)
    {
        auto l = levels.empty() ? nullptr : levels.back();
        for (auto& x : levels) if (x->at >= 0 && !x->rows[x->at].sub) l = x;
        if (!l || l->at < 0) { then(); return; }
        MarkRow(l->rows[l->at], m, false);
        if (wait) wait.Stop();
        wait = winrt::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread().CreateTimer();
        wait.Interval(std::chrono::milliseconds(45));
        wait.IsRepeating(true);
        wait.Tick([self = shared_from_this(), l, then, n = 0](auto&& t, auto&&) mutable
        {
            if (++n == 1) { MarkRow(l->rows[l->at], self->m, true); return; }
            t.Stop();
            then();
        });
        wait.Start();
    }
};
