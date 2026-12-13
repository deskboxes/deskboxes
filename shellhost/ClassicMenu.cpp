#include "pch.h"
#include "MenuModel.h"
#include "Log.h"

namespace dbx
{
    static std::wstring VerbOf(IContextMenu* cm, UINT offset)
    {
        wchar_t buf[256]{};
        // Some handlers return E_NOTIMPL or garbage; only accept a clean string.
        if (SUCCEEDED(cm->GetCommandString(offset, GCS_VERBW, nullptr, reinterpret_cast<LPSTR>(buf), ARRAYSIZE(buf))) && buf[0] && iswprint(buf[0]))
            return buf;
        char abuf[256]{};
        if (SUCCEEDED(cm->GetCommandString(offset, GCS_VERBA, nullptr, abuf, ARRAYSIZE(abuf))) && abuf[0] && isprint((unsigned char)abuf[0]))
            return Utf8ToWide(abuf);
        return {};
    }

    static void InitSubmenu(IContextMenu* cm, HMENU sub, UINT index)
    {
        // Dynamic submenus (Open with, Send to, New) are filled on WM_INITMENUPOPUP.
        winrt::com_ptr<IContextMenu3> cm3;
        winrt::com_ptr<IContextMenu2> cm2;
        LRESULT lr = 0;
        if (SUCCEEDED(cm->QueryInterface(IID_PPV_ARGS(cm3.put()))))
            cm3->HandleMenuMsg2(WM_INITMENUPOPUP, (WPARAM)sub, MAKELPARAM(index, FALSE), &lr);
        else if (SUCCEEDED(cm->QueryInterface(IID_PPV_ARGS(cm2.put()))))
            cm2->HandleMenuMsg(WM_INITMENUPOPUP, (WPARAM)sub, MAKELPARAM(index, FALSE));
    }

    void ReadClassicMenu(IContextMenu* cm, HMENU h, UINT idFirst, std::vector<MenuEntry>& out, int depth)
    {
        int n = GetMenuItemCount(h);
        for (int i = 0; i < n; ++i)
        {
            MENUITEMINFOW mii{ sizeof(mii) };
            mii.fMask = MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING | MIIM_BITMAP;
            wchar_t text[512]{};
            mii.dwTypeData = text; mii.cch = ARRAYSIZE(text) - 1;
            if (!GetMenuItemInfoW(h, i, TRUE, &mii)) continue;
            MenuEntry e;
            e.source = Source::Classic;
            if (mii.fType & MFT_SEPARATOR) { e.separator = true; out.push_back(std::move(e)); continue; }
            std::wstring raw = text;
            auto tab = raw.find(L'\t');
            if (tab != std::wstring::npos) e.accel = raw.substr(tab + 1);
            e.text = StripMnemonic(raw, &e.accessKey);
            e.classicId = mii.wID;
            e.disabled = (mii.fState & MFS_DISABLED) != 0;
            e.checked = (mii.fState & MFS_CHECKED) != 0;
            e.radio = (mii.fType & MFT_RADIOCHECK) != 0;
            e.isDefault = (mii.fState & MFS_DEFAULT) != 0;
            uintptr_t hraw = reinterpret_cast<uintptr_t>(mii.hbmpItem);
            e.classicBitmap = (hraw > 11 && mii.hbmpItem != HBMMENU_CALLBACK) ? mii.hbmpItem : nullptr;
            if (mii.fType & MFT_OWNERDRAW) e.id = L"<ownerdraw>";
            if (!mii.hSubMenu && mii.wID >= idFirst && mii.wID <= 0x7FFF)
                e.id = VerbOf(cm, mii.wID - idFirst);
            else if (mii.hSubMenu && mii.wID >= idFirst && mii.wID <= 0x7FFF)
                e.id = VerbOf(cm, mii.wID - idFirst); // some submenu owners have a verb (e.g. "New")
            e.classicPos = i;
            if (mii.hSubMenu)
            {
                e.hasSubmenu = true;
                e.classicSub = mii.hSubMenu;
                if (depth > 0)
                {
                    InitSubmenu(cm, mii.hSubMenu, i);
                    ReadClassicMenu(cm, mii.hSubMenu, idFirst, e.children, depth - 1);
                    e.childrenLoaded = true;
                }
            }
            out.push_back(std::move(e));
        }
    }

    HRESULT BuildClassic(BuiltMenu& m, const Selection& sel)
    {
        auto t0 = NowMs();
        HRESULT hr;
        if (m.req.background)
        {
            winrt::com_ptr<IShellFolder> folder;
            hr = ResolveFolder(m.req.folder, folder, m.folderItem);
            if (FAILED(hr)) return hr;
            m.siteFolder = m.folderItem;
            hr = folder->CreateViewObject(m.req.owner, IID_PPV_ARGS(m.classic.put()));
        }
        else
        {
            hr = sel.parent->GetUIObjectOf(m.req.owner, (UINT)sel.children.size(), const_cast<LPCITEMIDLIST*>(sel.children.data()), IID_IContextMenu, nullptr, m.classic.put_void());
        }
        if (FAILED(hr)) { Log(L"classic IContextMenu failed 0x%08X", hr); return hr; }
        auto tUi = NowMs();

        SetMenuSite(m.classic.get(), m.siteFolder.get());

        m.hmenu = CreatePopupMenu();
        if (!m.hmenu) return E_OUTOFMEMORY;
        UINT flags = CMF_NORMAL | (m.req.background ? 0 : (CMF_CANRENAME | CMF_ITEMMENU));
        if (m.req.shift) flags |= CMF_EXTENDEDVERBS;
        hr = m.classic->QueryContextMenu(m.hmenu, 0, m.idFirst, m.idLast, flags);
        if (FAILED(hr)) { Log(L"QueryContextMenu failed 0x%08X", hr); return hr; }
        auto tQuery = NowMs();
        // Top level only here; submenus are initialised lazily (they can be slow: Open with, Send to).
        ReadClassicMenu(m.classic.get(), m.hmenu, m.idFirst, m.classicAll, 0);
        m.msClassic = NowMs() - t0;
        Log(L"classic menu: IContextMenu %.1f ms, QueryContextMenu %.1f ms, %zu entries read in %.1f ms",
            tUi - t0, tQuery - tUi, m.classicAll.size(), NowMs() - tQuery);
        return S_OK;
    }

    static HRESULT InvokeInfo(BuiltMenu& m, LPCSTR verbA, LPCWSTR verbW, HWND owner, POINT pt)
    {
        CMINVOKECOMMANDINFOEX ici{ sizeof(ici) };
        ici.fMask = CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE | CMIC_MASK_ASYNCOK;
        if (GetKeyState(VK_SHIFT) < 0) ici.fMask |= CMIC_MASK_SHIFT_DOWN;
        if (GetKeyState(VK_CONTROL) < 0) ici.fMask |= CMIC_MASK_CONTROL_DOWN;
        ici.hwnd = owner;
        ici.lpVerb = verbA;
        ici.lpVerbW = verbW;
        ici.nShow = SW_SHOWNORMAL;
        ici.ptInvoke = pt;
        return m.classic ? m.classic->InvokeCommand(reinterpret_cast<CMINVOKECOMMANDINFO*>(&ici)) : E_UNEXPECTED;
    }

    // Both menu styles use the core for in-place rename, undoable delete and the same
    // OLE clipboard as Ctrl+C/X. The shell can report success for Copy/Cut without
    // putting anything on the clipboard when there is no Explorer view.
    const wchar_t* CoreItemCommand(const MenuRequest& req, const std::wstring& verb)
    {
        if (req.background || req.items.empty()) return nullptr;
        for (auto cmd : { L"rename", L"delete", L"copy", L"cut" })
            if (_wcsicmp(verb.c_str(), cmd) == 0) return cmd;
        return nullptr;
    }

    HRESULT InvokeClassic(BuiltMenu& m, const MenuEntry& e, HWND owner, POINT pt)
    {
        if (e.classicId < m.idFirst) return E_INVALIDARG;
        UINT off = e.classicId - m.idFirst;
        return InvokeInfo(m, MAKEINTRESOURCEA(off), MAKEINTRESOURCEW(off), owner, pt);
    }

    HRESULT InvokeClassicVerb(BuiltMenu& m, const wchar_t* verb, HWND owner, POINT pt)
    {
        // Prefer the command id the classic menu assigned to this verb (most reliable);
        // fall back to invoking by canonical verb string.
        for (auto& e : m.classicAll)
            if (!e.separator && _wcsicmp(e.id.c_str(), verb) == 0) return InvokeClassic(m, e, owner, pt);
        std::string a = WideToUtf8(verb);
        return InvokeInfo(m, a.c_str(), verb, owner, pt);
    }

    void LoadClassicSubmenu(BuiltMenu& m, MenuEntry& e)
    {
        if (e.childrenLoaded || !e.classicSub || !m.classic) return;
        e.childrenLoaded = true;
        InitSubmenu(m.classic.get(), e.classicSub, (UINT)std::max(e.classicPos, 0));
        ReadClassicMenu(m.classic.get(), e.classicSub, m.idFirst, e.children, 0);
    }

    // ---- ShellNew: the folder's "New" submenu (CLSID_NewMenu) ------------------------
    NewMenu::~NewMenu() { if (hmenu) DestroyMenu(hmenu); }

    std::unique_ptr<NewMenu> BuildNewMenu(IShellItem* folder, HWND owner)
    {
        auto n = std::make_unique<NewMenu>();
        if (!folder) return n;
        PIDLIST_ABSOLUTE pidl = nullptr;
        if (FAILED(SHGetIDListFromObject(folder, &pidl))) return n;
        winrt::com_ptr<IShellExtInit> init;
        HRESULT hr = CoCreateInstance(CLSID_NewMenu, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(init.put()));
        if (SUCCEEDED(hr)) hr = init->Initialize(pidl, nullptr, nullptr);
        CoTaskMemFree(pidl);
        if (FAILED(hr)) { Log(L"NewMenu init failed 0x%08X", hr); return n; }
        n->cm = init.try_as<IContextMenu>();
        if (!n->cm) return n;
        n->hmenu = CreatePopupMenu();
        if (!n->hmenu) return n;
        hr = n->cm->QueryContextMenu(n->hmenu, 0, 1, 0x7FFF, CMF_NORMAL);
        if (FAILED(hr)) { Log(L"NewMenu QueryContextMenu failed 0x%08X", hr); return n; }
        // CLSID_NewMenu adds one "New" popup; its items appear on WM_INITMENUPOPUP.
        HMENU sub = GetSubMenu(n->hmenu, 0);
        if (!sub) return n;
        InitSubmenu(n->cm.get(), sub, 0);
        ReadClassicMenu(n->cm.get(), sub, 1, n->items, 0);
        (void)owner;
        return n;
    }

    HRESULT InvokeNewMenu(NewMenu& n, const MenuEntry& e, HWND owner)
    {
        if (!n.cm || e.classicId < 1) return E_UNEXPECTED;
        CMINVOKECOMMANDINFOEX ici{ sizeof(ici) };
        ici.fMask = CMIC_MASK_UNICODE | CMIC_MASK_ASYNCOK;
        ici.hwnd = owner;
        UINT off = e.classicId - 1;
        ici.lpVerb = MAKEINTRESOURCEA(off); ici.lpVerbW = MAKEINTRESOURCEW(off);
        ici.nShow = SW_SHOWNORMAL;
        return n.cm->InvokeCommand(reinterpret_cast<CMINVOKECOMMANDINFO*>(&ici));
    }

    // ---- "Show more options": the real classic popup menu ------------------------------
    // Made and tracked in this process, as a File Explorer window does in its own. (Handed to
    // Explorer's desktop from here, its handlers' pictures came out on black and it often closed
    // at once or never showed: bitmaps and the foreground do not cross processes; 2026-11-28.)
    static IContextMenu* g_trackCm = nullptr;
    static std::vector<HMENU> g_ownSubs;    // submenus of Deskboxes' entries (no handler's)
    static bool g_tracking = false;
    static std::function<void()> g_run;
    static constexpr UINT WM_RUN = WM_APP + 1;

    static LRESULT CALLBACK ClassicOwnerProc(HWND h, UINT msg, WPARAM w, LPARAM l)
    {
        if (msg == WM_RUN)
        {
            auto f = std::move(g_run);
            g_run = nullptr;
            if (f) Guarded(L"the classic menu", f);
            return 0;
        }
        const bool ownSub = msg == WM_INITMENUPOPUP && std::find(g_ownSubs.begin(), g_ownSubs.end(), (HMENU)w) != g_ownSubs.end();
        if (g_trackCm && !ownSub && (msg == WM_INITMENUPOPUP || msg == WM_DRAWITEM || msg == WM_MEASUREITEM || msg == WM_MENUCHAR))
        {
            winrt::com_ptr<IContextMenu3> cm3;
            winrt::com_ptr<IContextMenu2> cm2;
            LRESULT lr = 0;
            if (SUCCEEDED(g_trackCm->QueryInterface(IID_PPV_ARGS(cm3.put()))) && SUCCEEDED(cm3->HandleMenuMsg2(msg, w, l, &lr)))
                return msg == WM_MENUCHAR ? lr : (msg == WM_INITMENUPOPUP ? 0 : TRUE);
            if (SUCCEEDED(g_trackCm->QueryInterface(IID_PPV_ARGS(cm2.put()))) && SUCCEEDED(cm2->HandleMenuMsg(msg, w, l)))
                return msg == WM_INITMENUPOPUP ? 0 : TRUE;
        }
        return DefWindowProcW(h, msg, w, l);
    }

    HWND ClassicOwner()
    {
        static HWND s_owner = [] {
            WNDCLASSW wc{}; wc.lpfnWndProc = ClassicOwnerProc; wc.hInstance = GetModuleHandleW(nullptr); wc.lpszClassName = L"DeskboxesClassicMenuOwner";
            RegisterClassW(&wc);
            return CreateWindowExW(WS_EX_TOOLWINDOW, wc.lpszClassName, L"", WS_POPUP, 0, 0, 0, 0, nullptr, nullptr, wc.hInstance, nullptr);
        }();
        return s_owner;
    }

    void RunFromMessage(std::function<void()> f)
    {
        g_run = std::move(f);
        PostMessageW(ClassicOwner(), WM_RUN, 0, 0);
    }

    bool CloseClassicMenu()
    {
        if (!g_tracking) return false;
        EndMenu();
        return true;
    }

    static constexpr UINT OWN_FIRST = 0x8000;

    // Deskboxes' entries into `menu` at `pos` (after which `pos` is past them).
    static void InsertOwn(HMENU menu, UINT& pos, const std::vector<MenuEntry>& items, std::vector<std::wstring>& ids)
    {
        for (auto& e : items)
        {
            if (e.separator) { if (InsertMenuW(menu, pos, MF_BYPOSITION | MF_SEPARATOR, 0, nullptr)) ++pos; continue; }
            std::wstring text;
            for (wchar_t c : e.text) { text += c; if (c == L'&') text += c; }
            if (!e.accel.empty()) text += L"\t" + e.accel;
            MENUITEMINFOW mi{ sizeof(mi) };
            mi.fMask = MIIM_ID | MIIM_STRING | MIIM_STATE | MIIM_FTYPE;
            mi.fType = e.radio ? MFT_RADIOCHECK : MFT_STRING;
            mi.fState = (e.checked ? MFS_CHECKED : 0) | (e.disabled ? MFS_DISABLED : 0);
            mi.dwTypeData = text.data();
            const auto firstId = ids.size();
            const auto firstSub = g_ownSubs.size();
            mi.wID = OWN_FIRST + (UINT)ids.size();
            ids.push_back(e.id);
            HMENU createdSub = nullptr;
            if (!e.children.empty())
            {
                createdSub = CreatePopupMenu();
                if (createdSub)
                {
                    g_ownSubs.push_back(createdSub);
                    UINT at = 0;
                    InsertOwn(createdSub, at, e.children, ids);
                    mi.fMask |= MIIM_SUBMENU;
                    mi.hSubMenu = createdSub;
                }
            }
            if (InsertMenuItemW(menu, pos, TRUE, &mi))
                ++pos;
            else
            {
                ids.resize(firstId);
                g_ownSubs.resize(firstSub);
                if (createdSub) DestroyMenu(createdSub);
            }
        }
    }

    static bool IsSeparator(HMENU menu, UINT pos)
    {
        MENUITEMINFOW mi{ sizeof(mi) }; mi.fMask = MIIM_FTYPE;
        return GetMenuItemInfoW(menu, pos, TRUE, &mi) && (mi.fType & MFT_SEPARATOR);
    }

    ClassicPick ShowClassicMenu(BuiltMenu& m, POINT pt)
    {
        ClassicPick pick;
        HWND owner = ClassicOwner();
        double t0 = NowMs();
        // A menu of its own (the one read for our menu had its submenus opened).
        winrt::com_ptr<IContextMenu> cm;
        Selection sel;
        HRESULT hr;
        if (m.req.background)
        {
            winrt::com_ptr<IShellFolder> folder;
            winrt::com_ptr<IShellItem> item;
            hr = ResolveFolder(m.req.folder, folder, item);
            if (SUCCEEDED(hr)) hr = folder->CreateViewObject(owner, IID_PPV_ARGS(cm.put()));
        }
        else
        {
            hr = ResolveSelection(m.req, sel);
            if (SUCCEEDED(hr)) hr = sel.parent->GetUIObjectOf(owner, (UINT)sel.children.size(), const_cast<LPCITEMIDLIST*>(sel.children.data()), IID_IContextMenu, nullptr, cm.put_void());
        }
        if (FAILED(hr)) { Log(L"show more options: no classic menu (0x%08X)", hr); return pick; }
        SetMenuSite(cm.get(), m.siteFolder.get());
        HMENU menu = CreatePopupMenu();
        if (!menu) return pick;
        constexpr UINT first = 1, last = 0x7FFF;
        UINT flags = CMF_NORMAL | (m.req.background ? 0 : (CMF_CANRENAME | CMF_ITEMMENU));
        if (m.req.shift) flags |= CMF_EXTENDEDVERBS;
        hr = cm->QueryContextMenu(menu, 0, first, last, flags);
        if (FAILED(hr)) Log(L"show more options: QueryContextMenu failed 0x%08X", hr);

        // Ours in it, from the bottom up (so the places found stay right).
        g_ownSubs.clear();
        std::vector<std::wstring> ids;
        HMENU newMenu = nullptr;
        int newAt = -1, propsAt = -1;
        for (int i = 0, n = GetMenuItemCount(menu); i < n; ++i)
        {
            MENUITEMINFOW mi{ sizeof(mi) }; mi.fMask = MIIM_ID | MIIM_SUBMENU | MIIM_FTYPE;
            if (!GetMenuItemInfoW(menu, i, TRUE, &mi) || (mi.fType & MFT_SEPARATOR) || mi.wID < first || mi.wID > last) continue;
            auto verb = VerbOf(cm.get(), mi.wID - first);
            if (mi.hSubMenu && _wcsicmp(verb.c_str(), L"New") == 0) { newAt = i; newMenu = mi.hSubMenu; }
            if (_wcsicmp(verb.c_str(), L"properties") == 0) propsAt = i;
        }
        auto put = [&](const std::vector<MenuEntry>& v, UINT at) { InsertOwn(menu, at, v, ids); };
        auto end = [&] { return (UINT)GetMenuItemCount(menu); };
        put(ClassicExtras(m.req, L""), end());
        put(ClassicExtras(m.req, L"beforeProperties"), propsAt >= 0 ? (UINT)propsAt : end());
        put(ClassicExtras(m.req, L"beforeNew"), newAt >= 0 ? (UINT)newAt : end());
        auto top = ClassicTop(m.req);
        if (!top.empty() && end() > 0) { MenuEntry s; s.separator = true; top.push_back(s); }
        put(top, 0);
        // No separator first, last or twice.
        bool prev = true;
        for (UINT p = 0; p < end();)
        {
            bool s = IsSeparator(menu, p);
            if (s && prev) DeleteMenu(menu, p, MF_BYPOSITION);
            else { prev = s; ++p; }
        }
        if (end() > 0 && IsSeparator(menu, end() - 1)) DeleteMenu(menu, end() - 1, MF_BYPOSITION);

        g_trackCm = cm.get();
        BOOL fg = SetForegroundWindow(owner);
        Log(L"show more options: classic menu, %u entries in %.0f ms%s", end(), NowMs() - t0, fg ? L"" : L" (no foreground)");
        g_tracking = true;
        SetLastError(0);
        UINT cmd = TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, owner, nullptr);
        if (!cmd && GetLastError()) Log(L"show more options: TrackPopupMenuEx error %lu", GetLastError());
        g_tracking = false;
        PostMessageW(owner, WM_NULL, 0, 0);
        g_ownSubs.clear();
        if (cmd >= OWN_FIRST && cmd - OWN_FIRST < ids.size())
            pick.command = pick.invoked = ids[cmd - OWN_FIRST];
        else if (cmd >= first && cmd <= last)
        {
            bool isNew = false;
            for (int i = 0, n = newMenu ? GetMenuItemCount(newMenu) : 0; i < n; ++i)
                if (GetMenuItemID(newMenu, i) == cmd) isNew = true;
            auto verb = VerbOf(cm.get(), cmd - first);
            pick.invoked = isNew ? L"new" : verb.empty() ? L"classic" : verb;
            if (auto core = isNew ? nullptr : CoreItemCommand(m.req, verb)) pick.command = core;
            else
            {
                CMINVOKECOMMANDINFOEX ici{ sizeof(ici) };
                ici.fMask = CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE | CMIC_MASK_ASYNCOK;
                if (GetKeyState(VK_SHIFT) < 0) ici.fMask |= CMIC_MASK_SHIFT_DOWN;
                if (GetKeyState(VK_CONTROL) < 0) ici.fMask |= CMIC_MASK_CONTROL_DOWN;
                ici.hwnd = owner;
                ici.lpVerb = MAKEINTRESOURCEA(cmd - first);
                ici.lpVerbW = MAKEINTRESOURCEW(cmd - first);
                ici.nShow = SW_SHOWNORMAL;
                ici.ptInvoke = pt;
                hr = cm->InvokeCommand(reinterpret_cast<CMINVOKECOMMANDINFO*>(&ici));
                Log(L"show more options: %s -> 0x%08X", pick.invoked.c_str(), hr);
            }
        }
        // (The foreground was ours: the core may take it, for a name edited in place.)
        if (!pick.command.empty()) AllowSetForegroundWindow(ASFW_ANY);
        g_trackCm = nullptr;
        DestroyMenu(menu); // (its submenus, and ours, go with it)
        return pick;
    }
}
