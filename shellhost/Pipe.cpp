#include "pch.h"
#include "Pipe.h"
#include "Log.h"

using namespace winrt;
using namespace winrt::Windows::Data::Json;

namespace dbx
{
    static std::wstring CurrentUserSid()
    {
        HANDLE tok = nullptr; std::wstring s;
        if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) return s;
        BYTE buf[256]; DWORD sz = 0;
        if (GetTokenInformation(tok, TokenUser, buf, sizeof(buf), &sz))
        {
            LPWSTR str = nullptr;
            if (ConvertSidToStringSidW(reinterpret_cast<TOKEN_USER*>(buf)->User.Sid, &str)) { s = str; LocalFree(str); }
        }
        CloseHandle(tok);
        return s;
    }

    bool Pipe::Listen(std::wstring const& name)
    {
        // Only the current user (and nobody else, not even administrators) may connect.
        std::wstring sid = CurrentUserSid();
        std::wstring sddl = L"D:P(A;;GA;;;" + sid + L")";
        PSECURITY_DESCRIPTOR sd = nullptr;
        if (sid.empty() || !ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(), SDDL_REVISION_1, &sd, nullptr))
        {
            Log(L"pipe: cannot build security descriptor (%lu)", GetLastError());
            return false;
        }
        SECURITY_ATTRIBUTES sa{ sizeof(sa), sd, FALSE };
        std::wstring path = L"\\\\.\\pipe\\" + name;
        pipe = CreateNamedPipeW(path.c_str(), PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                                1, 64 * 1024, 64 * 1024, 0, &sa);
        DWORD err = GetLastError();
        LocalFree(sd);
        if (pipe == INVALID_HANDLE_VALUE) { Log(L"pipe: CreateNamedPipe(%s) failed (%lu)", path.c_str(), err); return false; }
        readEv = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        writeEv = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        Log(L"pipe: listening on %s", path.c_str());
        return readEv && writeEv;
    }

    bool Pipe::Wait(BOOL ok, OVERLAPPED& ov, DWORD& n)
    {
        if (!ok && GetLastError() != ERROR_IO_PENDING) return false;
        return GetOverlappedResult(pipe, &ov, &n, TRUE) != FALSE;
    }

    bool Pipe::Connect()
    {
        OVERLAPPED ov{}; ov.hEvent = readEv;
        DWORD n = 0;
        BOOL c = ConnectNamedPipe(pipe, &ov);
        bool connected = c || GetLastError() == ERROR_PIPE_CONNECTED || (GetLastError() == ERROR_IO_PENDING && GetOverlappedResultEx(pipe, &ov, &n, 60000, FALSE));
        DWORD err = GetLastError();
        // (No core within a minute, twice what it tries for: it ended while this started.)
        if (!connected && CancelIoEx(pipe, &ov)) GetOverlappedResult(pipe, &ov, &n, TRUE);
        if (connected) Log(L"pipe: core connected");
        else Log(L"pipe connect failed (%lu)", err);
        return connected;
    }

    bool Pipe::ReadExact(void* buf, DWORD size)
    {
        BYTE* p = static_cast<BYTE*>(buf);
        OVERLAPPED ov{}; ov.hEvent = readEv;
        bool ok = true;
        while (size && ok)
        {
            DWORD n = 0; ResetEvent(readEv);
            ok = Wait(ReadFile(pipe, p, size, nullptr, &ov), ov, n) && n > 0;
            p += n; size -= n;
        }
        return ok;
    }

    bool Pipe::Read(std::string& body)
    {
        uint32_t len = 0;
        if (!ReadExact(&len, 4)) return false;
        if (len == 0 || len > kMaxFrame) { Log(L"pipe: bad frame length %u", len); return false; }
        body.assign(len, '\0');
        return ReadExact(body.data(), len);
    }

    bool Pipe::Write(JsonObject const& o)
    {
        o.SetNamedValue(L"v", JsonValue::CreateNumberValue(1));
        std::string body = WideToUtf8(o.Stringify().c_str());
        if (body.empty() || body.size() > kMaxFrame) return false;
        uint32_t len = (uint32_t)body.size();
        std::string frame;
        frame.resize(4 + body.size());
        memcpy(frame.data(), &len, 4);
        memcpy(frame.data() + 4, body.data(), body.size());
        std::lock_guard lock(writing);
        if (pipe == INVALID_HANDLE_VALUE || !writeEv) return false;
        OVERLAPPED ov{}; ov.hEvent = writeEv;
        ResetEvent(writeEv);
        DWORD n = 0;
        bool ok = Wait(WriteFile(pipe, frame.data(), (DWORD)frame.size(), nullptr, &ov), ov, n) && n == (DWORD)frame.size();
        DWORD err = ok ? 0 : GetLastError();
        if (!ok) Log(L"pipe write failed (%lu)", err);
        return ok;
    }

    JsonObject Msg(const wchar_t* type, double id)
    {
        JsonObject o;
        o.SetNamedValue(L"t", JsonValue::CreateStringValue(type));
        o.SetNamedValue(L"id", JsonValue::CreateNumberValue(id));
        return o;
    }

    IJsonValue Field(JsonObject const& o, const wchar_t* key, JsonValueType type)
    {
        if (!o || !o.HasKey(key)) return nullptr;
        auto value = o.GetNamedValue(key);
        return value.ValueType() == type ? value : nullptr;
    }

    std::wstring Str(JsonObject const& o, const wchar_t* key)
    {
        auto v = Field(o, key, JsonValueType::String);
        return v ? std::wstring(v.GetString().c_str()) : std::wstring();
    }

    bool Bool(JsonObject const& o, const wchar_t* key, bool fallback)
    {
        auto v = Field(o, key, JsonValueType::Boolean);
        return v ? v.GetBoolean() : fallback;
    }

    double Number(JsonObject const& o, const wchar_t* key, double fallback)
    {
        auto v = Field(o, key, JsonValueType::Number);
        return v ? v.GetNumber() : fallback;
    }
}
