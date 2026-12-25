// The feature clips in Settings (settings/*.mp4: a few silent seconds, looped).
#pragma once
#include <windows.h>
#include <functional>
#include <memory>
#include <string>

namespace dbx
{
    // Plays one clip: decoded by Windows on a thread of its own, without a graphics device, a frame
    // at a time. (Windows' media player took 65 to 90 MB and up to 180 MB of graphics memory for
    // each of them, and ten threads: a device, a decoder and a pipeline made for films.)
    class ClipPlayer
    {
    public:
        // `frame` is called on the player's thread when a frame is there to be taken (`Take`), and
        // not again until it was. `window`: nothing is decoded while it is minimized.
        static std::shared_ptr<ClipPlayer> Open(const std::wstring& file, HWND window, std::function<void()> frame);
        ~ClipPlayer();

        void Play();        // from the beginning
        void Pause();
        // Ends its thread, which is not waited for.
        void Close();

        // The frame there is (premultiplied BGRA, rows from the top) goes to `to`, `bytes` large.
        // False: there is none, or it is of another size. `play`: which Play() it is of, counted from 1.
        bool Take(uint8_t* to, size_t bytes, int& play);
        // Its size (0 until the first frame).
        void Size(int& w, int& h) const;
        int Played() const;

        struct Shared;

    private:
        explicit ClipPlayer(std::shared_ptr<Shared> s);
        std::shared_ptr<Shared> m_;
    };

    // NV12 (as Windows' decoder gives it) to BGRA. `full`: its values go from 0 to 255, not 16 to 235.
    void Nv12ToBgra(const uint8_t* y, const uint8_t* uv, ptrdiff_t stride, int w, int h, bool bt709, bool full, uint8_t* to);
}
