// Standalone CPU-only regression: private local named pipe, no WinUI, app instance,
// live profile, Explorer extension or GPU. Build with cl /EHsc /std:c++20.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include "../../shellhost/ReplyPipe.h"
#include <chrono>
#include <cstdint>
#include <cstring>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <thread>

static void check(bool ok, const char* message)
{
    if (!ok) { std::fprintf(stderr, "FAIL: %s (%lu)\n", message, GetLastError()); std::exit(1); }
}
struct Handle
{
    HANDLE h;
    ~Handle() { if (h && h != INVALID_HANDLE_VALUE) CloseHandle(h); }
};
static std::string framed(char tag, size_t body)
{
    std::string s(4 + body, tag);
    uint32_t len = static_cast<uint32_t>(body);
    std::memcpy(s.data(), &len, sizeof(len));
    return s;
}
static void readExact(HANDLE pipe, char* p, size_t size)
{
    while (size)
    {
        DWORD n = 0;
        check(ReadFile(pipe, p, (DWORD)size, &n, nullptr) && n > 0, "read from private pipe");
        p += n; size -= n;
    }
}
struct Pair
{
    Handle server{ INVALID_HANDLE_VALUE }, client{ INVALID_HANDLE_VALUE };
    Pair()
    {
        static unsigned instance = 0;
        const std::wstring name = LR"(\\.\pipe\dbx-host-reply-test-)" + std::to_wstring(GetCurrentProcessId()) + L"-" + std::to_wstring(++instance);
        server.h = CreateNamedPipeW(name.c_str(), PIPE_ACCESS_OUTBOUND | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1, 4096, 4096, 0, nullptr);
        check(server.h != INVALID_HANDLE_VALUE, "create private server");
        client.h = CreateFileW(name.c_str(), GENERIC_READ, 0, nullptr, OPEN_EXISTING, 0, nullptr);
        check(client.h != INVALID_HANDLE_VALUE, "connect private peer");
        Handle connected{CreateEventW(nullptr, TRUE, FALSE, nullptr)};
        OVERLAPPED connect{}; connect.hEvent = connected.h;
        check(ConnectNamedPipe(server.h, &connect) || GetLastError() == ERROR_PIPE_CONNECTED, "connection handshake");
    }
};

static void slowReader()
{
    Pair pipe;
    dbx::ReplyPipe replies;
    check(replies.Start(pipe.server.h), "start reply writer");
    std::string one = framed('A', 256 * 1024), two = framed('B', 333);
    const std::string expect = one + two;
    Handle started{CreateEventW(nullptr, TRUE, FALSE, nullptr)}, returned{CreateEventW(nullptr, TRUE, FALSE, nullptr)};
    std::thread producer([&] {
        SetEvent(started.h);
        check(replies.Send(std::move(one)) == ERROR_SUCCESS, "first frame accepted");
        check(replies.Send(std::move(two)) == ERROR_SUCCESS, "second frame accepted");
        SetEvent(returned.h);
    });
    check(WaitForSingleObject(started.h, 3000) == WAIT_OBJECT_0, "start sender");
    // This is a gate, not a throughput threshold. The peer does not issue a
    // single read until after this check. A caller waiting for the peer cannot pass.
    bool returnedBeforeRead = WaitForSingleObject(returned.h, 600) == WAIT_OBJECT_0;
    std::string actual(expect.size(), '\0');
    readExact(pipe.client.h, actual.data(), actual.size());
    producer.join();
    replies.Finish();
    check(actual == expect, "both frames delivered intact, in FIFO order");
    std::printf("FIFO bytes = %zu, correct; caller returned before first peer read = %s\n",
        actual.size(), returnedBeforeRead ? "yes" : "no");
    check(returnedBeforeRead, "caller blocked on an unread pipe");
}

static void drainBeforeExit()
{
    Pair pipe;
    dbx::ReplyPipe replies;
    check(replies.Start(pipe.server.h), "start draining writer");
    std::string first = framed('C', 512 * 1024), last = framed('D', 81);
    const auto expected = first + last;
    check(!replies.Send(std::move(first)) && !replies.Send(std::move(last)), "queue before graceful exit");
    std::string got(expected.size(), '\0');
    std::thread peer([&] { Sleep(20); readExact(pipe.client.h, got.data(), got.size()); });
    replies.Finish(std::chrono::seconds(2));
    peer.join();
    check(got == expected, "graceful exit drained both frames");
    check(replies.Send("late") == ERROR_BROKEN_PIPE, "no sends after finish");
    std::puts("graceful exit: last reply reached a slow but healthy peer");
}

static void unreadPeerAtExit()
{
    Pair pipe;
    dbx::ReplyPipe replies;
    check(replies.Start(pipe.server.h), "start writer for unread exit");
    check(!replies.Send(framed('X', 256 * 1024)), "queue frame to stalled peer");
    auto t = std::chrono::steady_clock::now();
    replies.Finish(std::chrono::milliseconds(30));
    auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t).count();
    check(ms < 750, "exit stayed bounded even though the peer never read");
    // The failed session is discarded, not reused with a truncated frame.
    DWORD avail = 0, err = 0;
    for (int i = 0; i < 300; ++i)
    {
        if (!PeekNamedPipe(pipe.client.h, nullptr, 0, nullptr, &avail, nullptr)) { err = GetLastError(); break; }
        Sleep(5);
    }
    check(err == ERROR_PIPE_NOT_CONNECTED || err == ERROR_BROKEN_PIPE, "peer saw teardown after cancelled write");
    std::printf("unread exit: returned in %lld ms; peer observed disconnect\n", (long long)ms);
}

static void boundedQueue()
{
    Pair pipe;
    dbx::ReplyPipe replies;
    check(replies.Start(pipe.server.h, 64 * 1024), "start small-budget writer");
    check(!replies.Send(framed('Q', 48 * 1024)), "first within budget");
    check(replies.Send(framed('R', 48 * 1024)) == ERROR_NOT_ENOUGH_QUOTA, "queued + in-flight bounded");
    check(replies.Send("late") == ERROR_NOT_ENOUGH_QUOTA, "stream terminal, no silent gap");
    replies.Finish();
    std::puts("bounded backlog: rejects overflow and further frames");
}

static void peerClosed()
{
    Pair pipe;
    dbx::ReplyPipe replies;
    check(replies.Start(pipe.server.h), "start disconnect test");
    CloseHandle(pipe.client.h); pipe.client.h = INVALID_HANDLE_VALUE;
    DWORD err = 0;
    for (int i = 0; i < 200 && !err; ++i) { err = replies.Send(framed('E', 15)); if (!err) Sleep(5); }
    check(err == ERROR_BROKEN_PIPE || err == ERROR_NO_DATA || err == ERROR_PIPE_NOT_CONNECTED, "closed peer stops writer");
    replies.Finish();
    std::puts("closed peer: later reply rejected");
}

int main()
{
    slowReader(); drainBeforeExit(); unreadPeerAtExit(); boundedQueue(); peerClosed();
    std::puts("5 host reply checks passed");
    return 0;
}
