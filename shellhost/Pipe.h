#pragma once
#include <mutex>
#include <string>
#include <windows.h>
#include <winrt/Windows.Data.Json.h>

namespace dbx
{
    // The host's end of a pipe to the core: frames of u32 LE length + UTF-8 JSON
    // (docs/ARCHITECTURE.md §11). Overlapped, so that a read waiting never holds up a write.
    // The menu host (Ipc.cpp) and the widget host (widgets/Host.cpp) each have one.
    class Pipe
    {
    public:
        static constexpr uint32_t kMaxFrame = 16u << 20;
        // Makes \\.\pipe\<name>, for the current user only. False: it could not be made.
        bool Listen(std::wstring const& name);
        // The reader thread's: waits for the core (a minute at most), then for each message in turn.
        // False: the core is gone.
        bool Connect();
        bool Read(std::string& body);
        // From any thread. (Adds the version.)
        bool Write(winrt::Windows::Data::Json::JsonObject const& o);

    private:
        bool Wait(BOOL ok, OVERLAPPED& ov, DWORD& n);
        bool ReadExact(void* buf, DWORD size);
        HANDLE pipe = INVALID_HANDLE_VALUE;
        HANDLE readEv = nullptr, writeEv = nullptr;
        std::mutex writing;
    };

    // A message's fields: what is missing or of another kind is empty.
    winrt::Windows::Data::Json::JsonObject Msg(const wchar_t* type, double id = 0);
    winrt::Windows::Data::Json::IJsonValue Field(winrt::Windows::Data::Json::JsonObject const& o, const wchar_t* key, winrt::Windows::Data::Json::JsonValueType type);
    std::wstring Str(winrt::Windows::Data::Json::JsonObject const& o, const wchar_t* key);
    bool Bool(winrt::Windows::Data::Json::JsonObject const& o, const wchar_t* key, bool fallback = false);
    double Number(winrt::Windows::Data::Json::JsonObject const& o, const wchar_t* key, double fallback = 0);
}
