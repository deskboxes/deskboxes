#pragma once
#include <windows.h>
#include <chrono>
#include <condition_variable>
#include <deque>
#include <memory>
#include <mutex>
#include <string>
#include <system_error>
#include <thread>

namespace dbx
{
    // One byte stream for menu and Settings replies, including acks from the reader
    // thread. Like the core-side transport, accept framed bytes in order without
    // making the UI thread wait for the other process to read. Acceptance is not
    // an acknowledgement from the core. JSON/WinRT objects stay on the producer.
    class ReplyPipe
    {
        struct State
        {
            HANDLE pipe = INVALID_HANDLE_VALUE, abort = nullptr, wrote = nullptr;
            std::mutex lock;
            std::condition_variable changed;
            std::deque<std::string> frames;
            size_t bytes = 0, count = 0, limit = 0; // include the frame currently being written
            DWORD error = ERROR_SUCCESS;
            bool closing = false, done = false;
            ~State()
            {
                if (wrote) CloseHandle(wrote);
                if (abort) CloseHandle(abort);
                if (pipe != INVALID_HANDLE_VALUE) CloseHandle(pipe);
            }

            // Only the writer uses this event or accesses bytes handed to WriteFile.
            DWORD Write(const std::string& frame)
            {
                size_t at = 0;
                HANDLE events[]{ abort, wrote };
                while (at < frame.size())
                {
                    if (WaitForSingleObject(abort, 0) == WAIT_OBJECT_0) return ERROR_OPERATION_ABORTED;
                    OVERLAPPED ov{}; ov.hEvent = wrote;
                    ResetEvent(wrote);
                    DWORD n = 0;
                    if (!WriteFile(pipe, frame.data() + at, (DWORD)(frame.size() - at), nullptr, &ov))
                    {
                        auto err = GetLastError();
                        if (err != ERROR_IO_PENDING) return err;
                        auto wait = WaitForMultipleObjects(2, events, FALSE, INFINITE);
                        if (wait != WAIT_OBJECT_0 + 1)
                        {
                            err = wait == WAIT_FAILED ? GetLastError() : ERROR_OPERATION_ABORTED;
                            // Cancellation is only a request. Keep the buffer and OVERLAPPED
                            // alive until completion, on this worker, never on a UI callback.
                            CancelIoEx(pipe, &ov);
                            GetOverlappedResult(pipe, &ov, &n, TRUE);
                            return err;
                        }
                    }
                    if (!GetOverlappedResult(pipe, &ov, &n, FALSE)) return GetLastError();
                    if (!n) return ERROR_WRITE_FAULT;
                    at += n;
                }
                return ERROR_SUCCESS;
            }

            void Run()
            {
                std::unique_lock guard(lock);
                for (;;)
                {
                    changed.wait(guard, [&] { return error || closing || !frames.empty(); });
                    if (error || frames.empty()) break;
                    std::string frame = std::move(frames.front()); frames.pop_front();
                    guard.unlock();
                    auto e = Write(frame);
                    guard.lock();
                    if (e && !error) error = e;
                    bytes -= frame.size(); --count;
                }
                frames.clear(); bytes = count = 0;
                const bool failed = error != ERROR_SUCCESS;
                guard.unlock();
                // Never send a later reply after a failed/partially transferred frame.
                // A disconnect is understood by both the core and the host's ReaderThread.
                if (failed) DisconnectNamedPipe(pipe);
                guard.lock();
                done = true;
                guard.unlock();
                changed.notify_all();
            }
        };
        std::shared_ptr<State> m_state; // assigned once, before producers start
        static constexpr size_t kMaxFrames = 4096;
    public:
        ReplyPipe() = default;
        ReplyPipe(const ReplyPipe&) = delete;
        ReplyPipe& operator=(const ReplyPipe&) = delete;

        bool Start(HANDLE pipe, size_t byteLimit = 64u << 20)
        {
            if (m_state) return false;
            auto s = std::make_shared<State>();
            HANDLE duplicate = nullptr;
            if (!DuplicateHandle(GetCurrentProcess(), pipe, GetCurrentProcess(), &duplicate, 0, FALSE, DUPLICATE_SAME_ACCESS)) return false;
            s->pipe = duplicate; s->limit = byteLimit;
            s->abort = CreateEventW(nullptr, TRUE, FALSE, nullptr);
            s->wrote = CreateEventW(nullptr, TRUE, FALSE, nullptr);
            if (!s->abort || !s->wrote) return false;
            // Each connection owns precisely one byte writer, including its private
            // pipe handle and events. Nothing on the worker references this host object.
            try { std::thread([s] { s->Run(); }).detach(); }
            catch (const std::system_error&) { return false; }
            m_state = std::move(s);
            return true;
        }

        DWORD Send(std::string frame)
        {
            auto* s = m_state.get();
            if (!s) return ERROR_INVALID_HANDLE;
            std::unique_lock guard(s->lock);
            if (s->error) return s->error;
            if (s->closing) return ERROR_BROKEN_PIPE;
            if (frame.size() > s->limit - s->bytes || s->count >= kMaxFrames)
            {
                // A peer that has stopped draining must not grow the host without
                // bound. Break this session rather than silently skipping a command
                // and allowing subsequent settings to be applied out of order.
                s->error = ERROR_NOT_ENOUGH_QUOTA;
                SetEvent(s->abort);
                guard.unlock(); s->changed.notify_all();
                return ERROR_NOT_ENOUGH_QUOTA;
            }
            s->frames.push_back(std::move(frame));
            s->bytes += s->frames.back().size(); ++s->count;
            guard.unlock(); s->changed.notify_one();
            return ERROR_SUCCESS;
        }

        // At explicit host exit only. Deliver queued replies to a healthy peer,
        // but do not join a wedged peer on the UI thread. The worker retains its
        // own resources through cancellation even if this deadline is exceeded.
        void Finish(std::chrono::milliseconds drain = std::chrono::milliseconds(250))
        {
            auto* s = m_state.get();
            if (!s) return;
            std::unique_lock guard(s->lock);
            s->closing = true;
            s->changed.notify_all();
            if (!s->changed.wait_for(guard, drain, [&] { return s->done; }))
            {
                if (!s->error) s->error = ERROR_OPERATION_ABORTED;
                SetEvent(s->abort);
            }
        }
        ~ReplyPipe() { Finish(std::chrono::milliseconds(0)); }
    };
}
