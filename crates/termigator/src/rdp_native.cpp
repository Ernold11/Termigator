#include "termigator/src/rdp_native.h"

#include <QtCore/QElapsedTimer>
#include <QtCore/QHash>
#include <QtCore/QLoggingCategory>

#ifdef Q_OS_WIN
#include <QtGui/QFocusEvent>
#include <QtGui/QResizeEvent>

#include <algorithm>
#include <functional>
#include <initializer_list>
#include <string>
#include <utility>

#include <QtCore/QSet>
#include <QtGui/QGuiApplication>

#include <windows.h>
#include <dwmapi.h>
#include <ocidl.h>
#include <ole2.h>
#include <oleauto.h>
#include <wrl/client.h>
#endif

Q_LOGGING_CATEGORY(lcRdp, "termigator.rdp", QtInfoMsg)

namespace termigator {

#ifdef Q_OS_WIN

using Microsoft::WRL::ComPtr;

namespace {

// ---- mstscax.dll's type library: members by name

ComPtr<ITypeLib> typeLib()
{
    static ComPtr<ITypeLib> lib = [] {
        ComPtr<ITypeLib> out;
        // The full path: never a planted mstscax.dll next to the program or in the working folder.
        wchar_t dir[MAX_PATH] = {};
        const UINT n = GetSystemDirectoryW(dir, MAX_PATH);
        if (n == 0 || n >= MAX_PATH)
            return out;
        const std::wstring path = std::wstring(dir) + L"\\mstscax.dll";
        const HRESULT hr = LoadTypeLibEx(path.c_str(), REGKIND_NONE, out.GetAddressOf());
        if (FAILED(hr))
            qCWarning(lcRdp, "cannot read the type library of mstscax.dll (0x%08lx)", ulong(hr));
        return out;
    }();
    return lib;
}

ComPtr<ITypeInfo> findType(const wchar_t *name)
{
    ComPtr<ITypeLib> lib = typeLib();
    if (!lib)
        return {};
    const UINT count = lib->GetTypeInfoCount();
    for (UINT i = 0; i < count; ++i) {
        BSTR found = nullptr;
        if (FAILED(lib->GetDocumentation(INT(i), &found, nullptr, nullptr, nullptr)))
            continue;
        const bool match = found && wcscmp(found, name) == 0;
        SysFreeString(found);
        ComPtr<ITypeInfo> info;
        if (match && SUCCEEDED(lib->GetTypeInfo(i, info.GetAddressOf())))
            return info;
    }
    return {};
}

// TYPEATTR for the lifetime of this object.
struct TypeAttr
{
    explicit TypeAttr(ITypeInfo *info)
        : m_info(info)
    {
        if (!info || FAILED(info->GetTypeAttr(&attr)))
            attr = nullptr;
    }
    ~TypeAttr()
    {
        if (attr)
            m_info->ReleaseTypeAttr(attr);
    }
    TypeAttr(const TypeAttr &) = delete;
    TypeAttr &operator=(const TypeAttr &) = delete;

    TYPEATTR *attr = nullptr;

private:
    ITypeInfo *m_info;
};

// The vtable flavour of an interface (a dual interface is listed as its dispinterface).
ComPtr<ITypeInfo> vtableInfo(ITypeInfo *info)
{
    TypeAttr at(info);
    if (!at.attr)
        return {};
    if (at.attr->typekind == TKIND_INTERFACE)
        return info;
    ComPtr<ITypeInfo> out;
    HREFTYPE ref = 0;
    if (at.attr->typekind == TKIND_DISPATCH && (at.attr->wTypeFlags & TYPEFLAG_FDUAL)
        && SUCCEEDED(info->GetRefTypeOfImplType(UINT(-1), &ref)) && SUCCEEDED(info->GetRefTypeInfo(ref, out.GetAddressOf())))
        return out;
    return {};
}

// The GUID of a type of the library (a coclass, an interface), or GUID_NULL.
GUID typeGuid(const wchar_t *name)
{
    ComPtr<ITypeInfo> info = findType(name);
    TypeAttr at(info.Get());
    return at.attr ? at.attr->guid : GUID_NULL;
}

QString hex(HRESULT hr)
{
    return QStringLiteral("0x%1").arg(ulong(hr), 8, 16, QLatin1Char('0'));
}

// One interface of the control, its members called by name (ITypeInfo::Invoke, which also works
// for the non-scriptable interfaces, and finds inherited members).
struct Late
{
    ComPtr<IUnknown> object; // the interface `info` describes
    ComPtr<ITypeInfo> info;
    QString name;

    explicit operator bool() const { return object && info; }

    HRESULT invoke(const wchar_t *member, WORD flags, VARIANT *args, UINT argc, VARIANT *result) const
    {
        if (!*this)
            return E_POINTER;
        MEMBERID id = MEMBERID_NIL;
        LPOLESTR n = const_cast<LPOLESTR>(member);
        HRESULT hr = info->GetIDsOfNames(&n, 1, &id);
        if (FAILED(hr))
            return hr;
        DISPID put = DISPID_PROPERTYPUT;
        DISPPARAMS params{args, nullptr, argc, 0};
        const bool isPut = flags & (DISPATCH_PROPERTYPUT | DISPATCH_PROPERTYPUTREF);
        if (isPut) {
            params.rgdispidNamedArgs = &put;
            params.cNamedArgs = 1;
        }
        VARIANT ignored;
        VariantInit(&ignored);
        EXCEPINFO ex{};
        UINT badArg = 0;
        hr = info->Invoke(object.Get(), id, flags, &params, isPut ? nullptr : (result ? result : &ignored), &ex, &badArg);
        VariantClear(&ignored);
        if (hr == DISP_E_EXCEPTION && FAILED(ex.scode))
            hr = ex.scode;
        SysFreeString(ex.bstrSource);
        SysFreeString(ex.bstrDescription);
        SysFreeString(ex.bstrHelpFile);
        return hr;
    }

    // Sets a property; a failure is logged (a setting this Windows lacks is not fatal).
    bool put(const wchar_t *member, VARIANT value) const
    {
        const HRESULT hr = invoke(member, DISPATCH_PROPERTYPUT, &value, 1, nullptr);
        if (FAILED(hr))
            qCInfo(lcRdp) << "cannot set" << QString::fromWCharArray(member) << "on" << name << hex(hr);
        return SUCCEEDED(hr);
    }

    HRESULT get(const wchar_t *member, VARIANT *out) const { return invoke(member, DISPATCH_PROPERTYGET, nullptr, 0, out); }
};

VARIANT boolValue(bool b)
{
    VARIANT v;
    VariantInit(&v);
    v.vt = VT_BOOL;
    v.boolVal = b ? VARIANT_TRUE : VARIANT_FALSE;
    return v;
}

VARIANT longValue(long n)
{
    VARIANT v;
    VariantInit(&v);
    v.vt = VT_I4;
    v.lVal = n;
    return v;
}

VARIANT uintValue(ulong n)
{
    VARIANT v;
    VariantInit(&v);
    v.vt = VT_UI4;
    v.ulVal = n;
    return v;
}

// A BSTR owned here; `secret` zeroes it before it is freed.
struct Bstr
{
    explicit Bstr(const QString &text, bool secret = false)
        : s(SysAllocStringLen(reinterpret_cast<const OLECHAR *>(text.utf16()), UINT(text.size())))
        , m_secret(secret)
    {
    }
    ~Bstr()
    {
        if (s && m_secret)
            SecureZeroMemory(s, SysStringByteLen(s));
        SysFreeString(s);
    }
    Bstr(const Bstr &) = delete;
    Bstr &operator=(const Bstr &) = delete;

    VARIANT value() const
    {
        VARIANT v;
        VariantInit(&v);
        v.vt = VT_BSTR;
        v.bstrVal = s; // borrowed: the caller does not clear it
        return v;
    }

    BSTR s;

private:
    bool m_secret;
};

// The first of `names` (newest first) that both the type library and `object` know.
Late wrap(IUnknown *object, std::initializer_list<const wchar_t *> names)
{
    if (!object)
        return {};
    for (const wchar_t *name : names) {
        ComPtr<ITypeInfo> found = findType(name);
        ComPtr<ITypeInfo> vt = found ? vtableInfo(found.Get()) : ComPtr<ITypeInfo>();
        TypeAttr at(vt.Get());
        if (!at.attr)
            continue;
        ComPtr<IUnknown> p;
        if (SUCCEEDED(object->QueryInterface(at.attr->guid, reinterpret_cast<void **>(p.GetAddressOf()))))
            return Late{p, vt, QString::fromWCharArray(name)};
    }
    return {};
}

// A settings object the control hands out as a property (AdvancedSettings2, …).
ComPtr<IUnknown> child(const Late &from, const wchar_t *member)
{
    VARIANT v;
    VariantInit(&v);
    ComPtr<IUnknown> out;
    if (SUCCEEDED(from.get(member, &v)) && (v.vt == VT_DISPATCH || v.vt == VT_UNKNOWN) && v.punkVal)
        v.punkVal->QueryInterface(IID_IUnknown, reinterpret_cast<void **>(out.GetAddressOf()));
    VariantClear(&v);
    return out;
}

// ---- see-through windows

// The hosts of remote desktops whose tab is on screen now (RdpSession::setOpaque).
QSet<HWND> opaqueHosts;

// Qt makes an alpha window see-through with DWM's blur behind (an empty blur region), which also
// takes the alpha of what GDI draws: the remote desktop, drawn with alpha 0, let the desktop show
// through. So the window `root` is opaque while it shows one, and see-through again after.
void updateSeeThrough(HWND root)
{
    if (!root)
        return;
    const auto windows = QGuiApplication::topLevelWindows();
    const auto top = std::find_if(windows.cbegin(), windows.cend(), [root](QWindow *w) {
        return w->handle() && reinterpret_cast<HWND>(w->winId()) == root;
    });
    if (top == windows.cend() || !(*top)->format().hasAlpha())
        return;
    const bool remote = std::any_of(opaqueHosts.cbegin(), opaqueHosts.cend(), [root](HWND h) {
        return GetAncestor(h, GA_ROOT) == root;
    });
    DWM_BLURBEHIND bb{};
    bb.dwFlags = DWM_BB_ENABLE;
    bb.fEnable = remote ? FALSE : TRUE;
    // Off takes no region: with DWM_BB_BLURREGION it fails (E_INVALIDARG) and the window stays see-through.
    if (!remote) {
        bb.dwFlags |= DWM_BB_BLURREGION;
        bb.hRgnBlur = CreateRectRgn(0, 0, -1, -1);
    }
    const HRESULT hr = DwmEnableBlurBehindWindow(root, &bb);
    if (bb.hRgnBlur)
        DeleteObject(bb.hRgnBlur);
    if (FAILED(hr))
        qCWarning(lcRdp) << "blur behind" << !remote << "failed" << hex(hr);
}

// ---- the window the control lives in

class HostWindow : public QWindow
{
public:
    std::function<void()> onResize;
    std::function<void()> onPress;
    std::function<void()> onFocusIn;

protected:

    void resizeEvent(QResizeEvent *event) override
    {
        QWindow::resizeEvent(event);
        if (onResize)
            onResize();
    }

    void focusInEvent(QFocusEvent *event) override
    {
        QWindow::focusInEvent(event);
        if (onFocusIn)
            onFocusIn();
    }

    // A press anywhere in the control (its windows are ours to watch through WM_PARENTNOTIFY).
    bool nativeEvent(const QByteArray &eventType, void *message, qintptr *result) override
    {
        const MSG *msg = static_cast<const MSG *>(message);
        if (eventType == "windows_generic_MSG" && msg && msg->message == WM_PARENTNOTIFY) {
            const UINT what = LOWORD(msg->wParam);
            if ((what == WM_LBUTTONDOWN || what == WM_RBUTTONDOWN || what == WM_MBUTTONDOWN) && onPress)
                onPress();
        }
        return QWindow::nativeEvent(eventType, message, result);
    }
};

// The events of the control (the IMsTscAxEvents dispinterface).
enum class Event { Connecting, Connected, LoginComplete, Disconnected, FatalError, FocusReleased, ConfirmClose, AutoReconnecting, AutoReconnected };

} // namespace

// ---- the OLE container (client site, in-place site and frame) and the event sink

struct RdpSession::Private
{
    RdpSession *q;
    HostWindow *host = nullptr;

    ComPtr<IOleObject> ole;
    ComPtr<IOleInPlaceObject> inPlace;
    Late client, advanced, secured, transport, nonScriptable, extended;
    ComPtr<IConnectionPoint> eventPoint;
    DWORD eventCookie = 0;
    GUID eventsIid = GUID_NULL;
    QHash<DISPID, Event> eventIds;
    IOleClientSite *site = nullptr; // ours, refcounted
    IDispatch *sink = nullptr;      // ours, refcounted

    bool fixedSize = false;
    bool loggedIn = false;
    // OnConnected came: a server that never sends LoginComplete (xrdp) still follows the tab, from the
    // next resize on (a Windows host is left to finish its logon first).
    bool connected = false;
    bool closing = false;
    QElapsedTimer keysGiven; // when the keyboard last went into the control (focusControl)
    QVariantMap sent;    // the geometry the session has
    QVariantMap pending; // the tab's newest geometry

    HWND hostHwnd() const { return host ? reinterpret_cast<HWND>(host->winId()) : nullptr; }
    bool create(QString *error);
    void layout();
    void focusControl();
    void applySettings(const QVariantMap &s, const QString &password);
    void applySize(const QVariantMap &geometry);
    void updateRemote();
    void onEvent(DISPID id, DISPPARAMS *params);
    QString disconnectText(long reason);
    void teardown();
};

namespace {

class Site final : public IOleClientSite, public IOleInPlaceSite, public IOleInPlaceFrame
{
public:
    explicit Site(RdpSession::Private *d)
        : m_d(d)
    {
    }

    // IUnknown
    STDMETHODIMP QueryInterface(REFIID iid, void **out) override
    {
        if (!out)
            return E_POINTER;
        *out = nullptr;
        if (iid == IID_IUnknown || iid == IID_IOleClientSite)
            *out = static_cast<IOleClientSite *>(this);
        else if (iid == IID_IOleWindow || iid == IID_IOleInPlaceSite)
            *out = static_cast<IOleInPlaceSite *>(this);
        else if (iid == IID_IOleInPlaceUIWindow || iid == IID_IOleInPlaceFrame)
            *out = static_cast<IOleInPlaceFrame *>(this);
        else
            return E_NOINTERFACE;
        AddRef();
        return S_OK;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++m_refs; }
    STDMETHODIMP_(ULONG) Release() override
    {
        const ULONG left = --m_refs;
        if (left == 0)
            delete this;
        return left;
    }

    // IOleClientSite
    STDMETHODIMP SaveObject() override { return E_NOTIMPL; }
    STDMETHODIMP GetMoniker(DWORD, DWORD, IMoniker **out) override
    {
        if (out)
            *out = nullptr;
        return E_NOTIMPL;
    }
    STDMETHODIMP GetContainer(IOleContainer **out) override
    {
        if (out)
            *out = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP ShowObject() override { return S_OK; }
    STDMETHODIMP OnShowWindow(BOOL) override { return S_OK; }
    STDMETHODIMP RequestNewObjectLayout() override { return E_NOTIMPL; }

    // IOleWindow (both the site and the frame)
    STDMETHODIMP GetWindow(HWND *out) override
    {
        if (!out)
            return E_POINTER;
        *out = m_d ? m_d->hostHwnd() : nullptr;
        return *out ? S_OK : E_FAIL;
    }
    STDMETHODIMP ContextSensitiveHelp(BOOL) override { return E_NOTIMPL; }

    // IOleInPlaceSite
    STDMETHODIMP CanInPlaceActivate() override { return S_OK; }
    STDMETHODIMP OnInPlaceActivate() override { return S_OK; }
    STDMETHODIMP OnUIActivate() override { return S_OK; }
    STDMETHODIMP GetWindowContext(IOleInPlaceFrame **frame, IOleInPlaceUIWindow **doc, LPRECT pos, LPRECT clip,
                                  LPOLEINPLACEFRAMEINFO info) override
    {
        if (!frame || !doc || !pos || !clip || !info)
            return E_POINTER;
        *frame = static_cast<IOleInPlaceFrame *>(this);
        AddRef();
        *doc = nullptr;
        const HWND hwnd = m_d ? m_d->hostHwnd() : nullptr;
        GetClientRect(hwnd, pos);
        *clip = *pos;
        info->fMDIApp = FALSE;
        info->hwndFrame = hwnd ? GetAncestor(hwnd, GA_ROOT) : nullptr;
        info->haccel = nullptr;
        info->cAccelEntries = 0;
        return S_OK;
    }
    STDMETHODIMP Scroll(SIZE) override { return E_NOTIMPL; }
    STDMETHODIMP OnUIDeactivate(BOOL) override { return S_OK; }
    STDMETHODIMP OnInPlaceDeactivate() override { return S_OK; }
    STDMETHODIMP DiscardUndoState() override { return E_NOTIMPL; }
    STDMETHODIMP DeactivateAndUndo() override { return E_NOTIMPL; }
    STDMETHODIMP OnPosRectChange(LPCRECT) override { return S_OK; } // the tab decides the size

    // IOleInPlaceUIWindow
    STDMETHODIMP GetBorder(LPRECT) override { return INPLACE_E_NOTOOLSPACE; }
    STDMETHODIMP RequestBorderSpace(LPCBORDERWIDTHS) override { return INPLACE_E_NOTOOLSPACE; }
    STDMETHODIMP SetBorderSpace(LPCBORDERWIDTHS) override { return S_OK; }
    STDMETHODIMP SetActiveObject(IOleInPlaceActiveObject *, LPCOLESTR) override { return S_OK; }

    // IOleInPlaceFrame
    STDMETHODIMP InsertMenus(HMENU, LPOLEMENUGROUPWIDTHS) override { return E_NOTIMPL; }
    STDMETHODIMP SetMenu(HMENU, HOLEMENU, HWND) override { return S_OK; }
    STDMETHODIMP RemoveMenus(HMENU) override { return E_NOTIMPL; }
    STDMETHODIMP SetStatusText(LPCOLESTR) override { return S_OK; }
    STDMETHODIMP EnableModeless(BOOL) override { return S_OK; }
    STDMETHODIMP TranslateAccelerator(LPMSG, WORD) override { return S_FALSE; }

    void detach() { m_d = nullptr; }

private:
    RdpSession::Private *m_d;
    ULONG m_refs = 1;
};

class Sink final : public IDispatch
{
public:
    Sink(RdpSession::Private *d, GUID iid)
        : m_d(d)
        , m_iid(iid)
    {
    }

    STDMETHODIMP QueryInterface(REFIID iid, void **out) override
    {
        if (!out)
            return E_POINTER;
        *out = nullptr;
        if (iid == IID_IUnknown || iid == IID_IDispatch || iid == m_iid) {
            *out = static_cast<IDispatch *>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++m_refs; }
    STDMETHODIMP_(ULONG) Release() override
    {
        const ULONG left = --m_refs;
        if (left == 0)
            delete this;
        return left;
    }

    STDMETHODIMP GetTypeInfoCount(UINT *count) override
    {
        if (count)
            *count = 0;
        return S_OK;
    }
    STDMETHODIMP GetTypeInfo(UINT, LCID, ITypeInfo **) override { return E_NOTIMPL; }
    STDMETHODIMP GetIDsOfNames(REFIID, LPOLESTR *, UINT, LCID, DISPID *) override { return E_NOTIMPL; }
    STDMETHODIMP Invoke(DISPID id, REFIID, LCID, WORD, DISPPARAMS *params, VARIANT *, EXCEPINFO *, UINT *) override
    {
        if (m_d)
            m_d->onEvent(id, params);
        return S_OK;
    }

    void detach() { m_d = nullptr; }

private:
    RdpSession::Private *m_d;
    GUID m_iid;
    ULONG m_refs = 1;
};

// An integer argument of an event (they arrive last-first in rgvarg).
long eventArg(DISPPARAMS *params, UINT fromEnd)
{
    if (!params || fromEnd >= params->cArgs)
        return 0;
    VARIANT v;
    VariantInit(&v);
    const long n = SUCCEEDED(VariantChangeType(&v, &params->rgvarg[fromEnd], 0, VT_I4)) ? v.lVal : 0;
    VariantClear(&v);
    return n;
}

} // namespace

bool RdpSession::Private::create(QString *error)
{
    const HWND hwnd = hostHwnd();
    if (!typeLib() || !hwnd) {
        *error = RdpSession::tr("The Remote Desktop control (mstscax.dll) is not available.");
        return false;
    }
    // The newest control this Windows has (9 = Windows 8.1: UpdateSessionDisplaySettings).
    for (const wchar_t *name : {L"MsRdpClient11NotSafeForScripting", L"MsRdpClient10NotSafeForScripting",
                                L"MsRdpClient9NotSafeForScripting"}) {
        const GUID clsid = typeGuid(name);
        if (clsid != GUID_NULL
            && SUCCEEDED(CoCreateInstance(clsid, nullptr, CLSCTX_INPROC_SERVER, IID_IOleObject,
                                          reinterpret_cast<void **>(ole.GetAddressOf())))) {
            qCInfo(lcRdp) << "control" << QString::fromWCharArray(name);
            break;
        }
    }
    if (!ole) {
        *error = RdpSession::tr("The Remote Desktop control (mstscax.dll) could not be created.");
        return false;
    }
    site = new Site(this);
    ole->SetClientSite(site);
    RECT rc{};
    GetClientRect(hwnd, &rc);
    HRESULT hr = ole->DoVerb(OLEIVERB_INPLACEACTIVATE, nullptr, site, 0, hwnd, &rc);
    if (FAILED(hr) || FAILED(ole.As(&inPlace))) {
        *error = RdpSession::tr("The Remote Desktop control did not start (%1).").arg(hex(hr));
        teardown();
        return false;
    }
    client = wrap(ole.Get(), {L"IMsRdpClient10", L"IMsRdpClient9", L"IMsRdpClient8", L"IMsRdpClient7", L"IMsRdpClient6",
                              L"IMsRdpClient5", L"IMsRdpClient4", L"IMsRdpClient2", L"IMsRdpClient", L"IMsTscAx"});
    advanced = wrap(child(client, L"AdvancedSettings2").Get(),
                    {L"IMsRdpClientAdvancedSettings8", L"IMsRdpClientAdvancedSettings7", L"IMsRdpClientAdvancedSettings6",
                     L"IMsRdpClientAdvancedSettings5", L"IMsRdpClientAdvancedSettings4", L"IMsRdpClientAdvancedSettings"});
    secured = wrap(child(client, L"SecuredSettings2").Get(), {L"IMsRdpClientSecuredSettings2", L"IMsRdpClientSecuredSettings"});
    transport = wrap(child(client, L"TransportSettings").Get(),
                     {L"IMsRdpClientTransportSettings4", L"IMsRdpClientTransportSettings3", L"IMsRdpClientTransportSettings2",
                      L"IMsRdpClientTransportSettings"});
    nonScriptable = wrap(ole.Get(), {L"IMsRdpClientNonScriptable7", L"IMsRdpClientNonScriptable6", L"IMsRdpClientNonScriptable5",
                                     L"IMsRdpClientNonScriptable4", L"IMsRdpClientNonScriptable3", L"IMsTscNonScriptable"});
    extended = wrap(ole.Get(), {L"IMsRdpExtendedSettings"});
    qCInfo(lcRdp) << "interfaces" << client.name << advanced.name << secured.name << transport.name << nonScriptable.name
                  << extended.name;
    if (!client || !advanced) {
        *error = RdpSession::tr("This Remote Desktop control is too old (Windows 8.1 or newer is needed).");
        teardown();
        return false;
    }

    // Events: the dispinterface's member ids by name.
    ComPtr<ITypeInfo> events = findType(L"IMsTscAxEvents");
    TypeAttr at(events.Get());
    ComPtr<IConnectionPointContainer> points;
    if (at.attr && SUCCEEDED(ole.As(&points))) {
        eventsIid = at.attr->guid;
        const std::pair<const wchar_t *, Event> names[] = {
            {L"OnConnecting", Event::Connecting},
            {L"OnConnected", Event::Connected},
            {L"OnLoginComplete", Event::LoginComplete},
            {L"OnDisconnected", Event::Disconnected},
            {L"OnFatalError", Event::FatalError},
            {L"OnFocusReleased", Event::FocusReleased},
            {L"OnConfirmClose", Event::ConfirmClose},
            {L"OnAutoReconnecting", Event::AutoReconnecting},
            {L"OnAutoReconnected", Event::AutoReconnected},
        };
        for (const auto &[name, event] : names) {
            MEMBERID id = MEMBERID_NIL;
            LPOLESTR n = const_cast<LPOLESTR>(name);
            if (SUCCEEDED(events->GetIDsOfNames(&n, 1, &id)))
                eventIds.insert(id, event);
        }
        sink = new Sink(this, eventsIid);
        if (FAILED(points->FindConnectionPoint(eventsIid, eventPoint.GetAddressOf()))
            || FAILED(eventPoint->Advise(sink, &eventCookie)))
            qCWarning(lcRdp, "no events from the control: the tab cannot see the session end");
    }
    layout();
    return true;
}

// The control fills the host window (device pixels).
void RdpSession::Private::layout()
{
    if (!inPlace)
        return;
    RECT rc{};
    GetClientRect(hostHwnd(), &rc);
    qCDebug(lcRdp) << "layout" << rc.right - rc.left << "x" << rc.bottom - rc.top;
    inPlace->SetObjectRects(&rc, &rc);
}

void RdpSession::Private::focusControl()
{
    if (!inPlace)
        return;
    // SetFocus into a window of another top-level activates that one: only while ours is in front
    // (a tab just detached would otherwise pull the main window over its new window).
    if (GetAncestor(hostHwnd(), GA_ROOT) != GetForegroundWindow())
        return;
    HWND control = nullptr;
    if (SUCCEEDED(inPlace->GetWindow(&control)) && control && control != GetFocus() && !IsChild(control, GetFocus())) {
        qCDebug(lcRdp) << "keys to the control";
        keysGiven.start();
        SetFocus(control);
    }
}

void RdpSession::Private::applySettings(const QVariantMap &s, const QString &password)
{
    const Bstr server(s.value(QStringLiteral("server")).toString());
    client.put(L"Server", server.value());
    for (const auto &[member, key] : {std::pair{L"UserName", "user"}, std::pair{L"Domain", "domain"}}) {
        const QString text = s.value(QLatin1StringView(key)).toString();
        if (!text.isEmpty()) {
            const Bstr value(text);
            client.put(member, value.value());
        }
    }
    advanced.put(L"RDPPort", longValue(s.value(QStringLiteral("port"), 3389).toInt()));
    // Network level authentication, a certificate warning as in mstsc, the tab owns the window.
    advanced.put(L"EnableCredSspSupport", boolValue(true));
    advanced.put(L"AuthenticationLevel", uintValue(2));
    advanced.put(L"ContainerHandledFullScreen", longValue(1));
    advanced.put(L"EnableAutoReconnect", boolValue(true));
    const QVariant clipboard = s.value(QStringLiteral("clipboard"));
    if (clipboard.isValid() && !clipboard.isNull())
        advanced.put(L"RedirectClipboard", boolValue(clipboard.toBool()));
    // 0 = play here, 2 = not at all (mstsc's audiomode).
    secured.put(L"AudioRedirectionMode", longValue(s.value(QStringLiteral("sound")).toBool() ? 0 : 2));
    if (s.value(QStringLiteral("microphone")).toBool())
        advanced.put(L"AudioCaptureRedirectionMode", boolValue(true));

    const QString gateway = s.value(QStringLiteral("gateway")).toString();
    if (!gateway.isEmpty()) {
        const Bstr host(gateway);
        transport.put(L"GatewayHostname", host.value());
        transport.put(L"GatewayUsageMethod", uintValue(1));        // always
        transport.put(L"GatewayProfileUsageMethod", uintValue(1)); // explicit settings
        transport.put(L"GatewayCredsSource", uintValue(4));        // any (as mstsc chooses)
        const QString gwUser = s.value(QStringLiteral("gatewayUser")).toString();
        const QString gwDomain = s.value(QStringLiteral("gatewayDomain")).toString();
        if (!gwUser.isEmpty()) {
            const Bstr u(gwUser);
            transport.put(L"GatewayUsername", u.value());
        }
        if (!gwDomain.isEmpty()) {
            const Bstr dom(gwDomain);
            transport.put(L"GatewayDomain", dom.value());
        }
    }

    if (!password.isEmpty()) {
        const Bstr secret(password, true);
        if (!advanced.put(L"ClearTextPassword", secret.value()))
            nonScriptable.put(L"ClearTextPassword", secret.value());
    } else {
        // No saved password: the control asks, as mstsc would (never saving it).
        nonScriptable.put(L"PromptForCredentials", boolValue(true));
        nonScriptable.put(L"AllowPromptingForCredentials", boolValue(true));
        nonScriptable.put(L"AllowCredentialSaving", boolValue(false));
    }
    const int fixedWidth = s.value(QStringLiteral("fixedWidth")).toInt();
    const int fixedHeight = s.value(QStringLiteral("fixedHeight")).toInt();
    fixedSize = fixedWidth > 0 && fixedHeight > 0;
    // A fixed desktop is scaled into the tab; a following one has the tab's size.
    advanced.put(L"SmartSizing", boolValue(fixedSize));
    if (fixedSize) {
        client.put(L"DesktopWidth", longValue(fixedWidth));
        client.put(L"DesktopHeight", longValue(fixedHeight));
    }
}

// The start size and scale (before Connect).
void RdpSession::Private::applySize(const QVariantMap &g)
{
    if (g.isEmpty())
        return;
    if (!fixedSize) {
        client.put(L"DesktopWidth", longValue(g.value(QStringLiteral("width")).toInt()));
        client.put(L"DesktopHeight", longValue(g.value(QStringLiteral("height")).toInt()));
    }
    if (extended) {
        for (const auto &[name, key] : {std::pair{L"DesktopScaleFactor", "desktopScale"}, std::pair{L"DeviceScaleFactor", "deviceScale"}}) {
            const Bstr property(QString::fromWCharArray(name));
            VARIANT value = uintValue(g.value(QLatin1StringView(key)).toUInt());
            // put_Property(BSTR name, VARIANT *value): arguments last-first, the value by reference.
            VARIANT args[2];
            VariantInit(&args[0]);
            args[0].vt = VT_VARIANT | VT_BYREF;
            args[0].pvarVal = &value;
            args[1] = property.value();
            const HRESULT hr = extended.invoke(L"Property", DISPATCH_PROPERTYPUT, args, 2, nullptr);
            if (FAILED(hr))
                qCInfo(lcRdp) << "cannot set" << QString::fromWCharArray(name) << hex(hr);
        }
    }
    sent = g;
}

// The newest tab geometry to the logged-in session: the display update (Windows 8.1 / Server
// 2012 R2 and newer hosts), else a reconnect at the new size.
void RdpSession::Private::updateRemote()
{
    if (!(loggedIn || connected) || fixedSize || pending.isEmpty() || pending == sent)
        return;
    const auto n = [this](const char *key) { return pending.value(QLatin1StringView(key)).toUInt(); };
    const ulong width = n("width"), height = n("height");
    // Arguments last-first.
    VARIANT args[7] = {uintValue(n("deviceScale")), uintValue(n("desktopScale")), uintValue(0) /* landscape */,
                       uintValue(n("physicalHeight")), uintValue(n("physicalWidth")), uintValue(height), uintValue(width)};
    HRESULT hr = client.invoke(L"UpdateSessionDisplaySettings", DISPATCH_METHOD, args, 7, nullptr);
    if (FAILED(hr)) {
        qCInfo(lcRdp) << "display update refused" << hex(hr) << "- reconnecting at" << width << "x" << height;
        VARIANT size[2] = {uintValue(height), uintValue(width)};
        VARIANT status;
        VariantInit(&status);
        hr = client.invoke(L"Reconnect", DISPATCH_METHOD, size, 2, &status);
        VariantClear(&status);
        if (FAILED(hr))
            qCInfo(lcRdp) << "reconnect refused" << hex(hr);
    }
    sent = pending;
}

QString RdpSession::Private::disconnectText(long reason)
{
    // 1: we disconnected; 2 and 3: the remote side ended the session.
    if (reason == 1)
        return QString();
    VARIANT ext;
    VariantInit(&ext);
    ulong extended = 0;
    if (SUCCEEDED(client.get(L"ExtendedDisconnectReason", &ext)) && SUCCEEDED(VariantChangeType(&ext, &ext, 0, VT_UI4)))
        extended = ext.ulVal;
    VariantClear(&ext);
    VARIANT args[2] = {uintValue(extended), uintValue(ulong(reason))};
    VARIANT text;
    VariantInit(&text);
    QString out;
    if (SUCCEEDED(client.invoke(L"GetErrorDescription", DISPATCH_METHOD, args, 2, &text)) && text.vt == VT_BSTR && text.bstrVal)
        out = QString::fromWCharArray(text.bstrVal, int(SysStringLen(text.bstrVal))).trimmed();
    VariantClear(&text);
    return out.isEmpty() ? RdpSession::tr("Disconnected (code %1).").arg(reason) : out;
}

void RdpSession::Private::onEvent(DISPID id, DISPPARAMS *params)
{
    const auto it = eventIds.constFind(id);
    if (it == eventIds.constEnd()) {
        qCDebug(lcRdp) << "event" << id << "(not handled)";
        return;
    }
    qCDebug(lcRdp) << "event" << id << int(*it);
    switch (*it) {
    case Event::Connecting:
    case Event::AutoReconnecting:
        q->setState(Connecting);
        break;
    case Event::Connected:
        // Shown from here on, as mstsc does: a server with a login screen of its own (xrdp, a
        // Windows host without NLA) sends no LoginComplete until someone logs in on that screen,
        // which the "Connecting…" overlay would otherwise hide for good.
        qCInfo(lcRdp) << "connected";
        connected = true;
        q->setState(RdpSession::Connected);
        break;
    case Event::LoginComplete:
    case Event::AutoReconnected:
        qCInfo(lcRdp) << "logged in";
        loggedIn = true;
        q->setState(RdpSession::Connected);
        updateRemote(); // the tab may have changed size while connecting
        break;
    case Event::Disconnected: {
        loggedIn = false;
        connected = false;
        const QString text = disconnectText(eventArg(params, 0));
        qCInfo(lcRdp) << "disconnected" << eventArg(params, 0) << text;
        if (closing) {
            teardown();
            Q_EMIT q->closed();
            return;
        }
        q->setState(Disconnected, text);
        break;
    }
    case Event::FatalError:
        loggedIn = false;
        connected = false;
        q->setState(Disconnected, RdpSession::tr("The Remote Desktop control failed (error %1).").arg(eventArg(params, 0)));
        break;
    case Event::FocusReleased:
        Q_EMIT q->focusReleased();
        break;
    case Event::ConfirmClose:
        // OnConfirmClose(VARIANT_BOOL *pfAllowClose)
        if (params && params->cArgs > 0 && params->rgvarg[0].vt == (VT_BOOL | VT_BYREF) && params->rgvarg[0].pboolVal)
            *params->rgvarg[0].pboolVal = VARIANT_TRUE;
        break;
    }
}

void RdpSession::Private::teardown()
{
    if (eventPoint && eventCookie)
        eventPoint->Unadvise(eventCookie);
    eventPoint.Reset();
    eventCookie = 0;
    client = advanced = secured = transport = nonScriptable = extended = Late();
    if (inPlace)
        inPlace->InPlaceDeactivate();
    inPlace.Reset();
    if (ole) {
        ole->Close(OLECLOSE_NOSAVE);
        ole->SetClientSite(nullptr);
    }
    ole.Reset();
    if (sink) {
        static_cast<Sink *>(sink)->detach();
        sink->Release();
        sink = nullptr;
    }
    if (site) {
        static_cast<Site *>(site)->detach();
        site->Release();
        site = nullptr;
    }
    loggedIn = false;
    connected = false;
    eventIds.clear();
}

RdpSession::RdpSession(QObject *parent)
    : QObject(parent)
    , d(new Private{this})
{
    auto *host = new HostWindow;
    host->setFlags(Qt::FramelessWindowHint);
    host->onResize = [this] { d->layout(); };
    host->onFocusIn = [this] { d->focusControl(); };
    host->onPress = [this] {
        d->focusControl();
        Q_EMIT activated();
    };
    d->host = host;
    m_window = host;
}

RdpSession::~RdpSession()
{
    d->closing = true;
    d->teardown();
    if (const HWND host = d->hostHwnd(); opaqueHosts.remove(host))
        updateSeeThrough(GetAncestor(host, GA_ROOT));
    delete m_window.data(); // the control's windows go with it
}

bool RdpSession::isAvailable() const
{
    return true;
}

void RdpSession::connectTo(const QVariantMap &settings, const QString &password, const QVariantMap &geometry)
{
    if (m_state == Connecting || m_state == Connected)
        return;
    d->closing = false;
    // A fresh control each time: a reused one could keep the last login's password or domain.
    d->teardown();
    QString error;
    if (!d->create(&error)) {
        setState(Disconnected, error);
        return;
    }
    d->applySettings(settings, password);
    d->applySize(geometry);
    d->pending = geometry;
    setState(Connecting);
    const HRESULT hr = d->client.invoke(L"Connect", DISPATCH_METHOD, nullptr, 0, nullptr);
    if (FAILED(hr))
        setState(Disconnected, tr("Could not connect (%1).").arg(hex(hr)));
}

void RdpSession::resize(const QVariantMap &geometry)
{
    if (geometry.isEmpty())
        return;
    d->pending = geometry;
    d->layout(); // the host may have moved to another window (detach) without a resize of its own
    d->updateRemote();
}

void RdpSession::setFocused(bool focused)
{
    const HWND host = d->hostHwnd();
    if (!host || !d->ole)
        return;
    qCDebug(lcRdp) << "setFocused" << focused;
    if (focused) {
        d->focusControl();
    } else if (IsChild(host, GetFocus())) {
        // Qt reports the container losing focus when the keys move into the control's own
        // (non-Qt) window: that echo of focusControl() is no reason to take them back, and doing
        // so bounced the focus between the two for good (the app stopped responding).
        if (d->keysGiven.isValid() && d->keysGiven.elapsed() < 500)
            return;
        // Back to the Qt window: its keys must not keep going to the remote desktop.
        SetFocus(GetAncestor(host, GA_ROOT));
    }
}

void RdpSession::setShown(bool shown)
{
    const HWND host = d->hostHwnd();
    if (!host)
        return;
    qCDebug(lcRdp) << "shown" << shown;
    if (!shown && IsChild(host, GetFocus()))
        SetFocus(GetAncestor(host, GA_ROOT)); // no keys into a hidden desktop
    ShowWindow(host, shown ? SW_SHOWNA : SW_HIDE);
    if (shown)
        d->layout();
}

void RdpSession::setOpaque(bool opaque)
{
    const HWND host = d->hostHwnd();
    if (!host)
        return;
    const bool changed = opaque ? !opaqueHosts.contains(host) : opaqueHosts.contains(host);
    if (opaque)
        opaqueHosts.insert(host);
    else
        opaqueHosts.remove(host);
    if (changed)
        updateSeeThrough(GetAncestor(host, GA_ROOT));
}

void RdpSession::close()
{
    if (d->closing)
        return;
    d->closing = true;
    if (d->ole && (m_state == Connecting || m_state == Connected)
        && SUCCEEDED(d->client.invoke(L"Disconnect", DISPATCH_METHOD, nullptr, 0, nullptr)))
        return; // OnDisconnected tears down and emits closed
    d->teardown();
    Q_EMIT closed();
}

#else // !Q_OS_WIN

struct RdpSession::Private
{
};

RdpSession::RdpSession(QObject *parent)
    : QObject(parent)
    , d(new Private)
{
}

RdpSession::~RdpSession() = default;

bool RdpSession::isAvailable() const
{
    return false;
}

void RdpSession::connectTo(const QVariantMap &, const QString &, const QVariantMap &)
{
    setState(Disconnected, tr("RDP in a tab needs Windows."));
}

void RdpSession::resize(const QVariantMap &)
{
}

void RdpSession::setFocused(bool)
{
}

void RdpSession::setShown(bool)
{
}

void RdpSession::setOpaque(bool)
{
}

void RdpSession::close()
{
    Q_EMIT closed();
}

#endif

void RdpSession::setState(State state, const QString &message)
{
    if (m_state == state && m_message == message)
        return;
    m_state = state;
    m_message = message;
    Q_EMIT stateChanged();
}

} // namespace termigator
