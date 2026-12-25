#include "Clip.h"
#include "Log.h"
#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <mutex>
#include <thread>
#include <vector>
#include <emmintrin.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <mferror.h>
#include <codecapi.h>
#include <strmif.h>
#include <wrl/client.h>

using Microsoft::WRL::ComPtr;

namespace dbx
{
    struct ClipPlayer::Shared
    {
        std::wstring file;
        HWND window = nullptr;
        std::function<void()> frame;

        std::mutex lock;                    // of all below
        std::condition_variable wake;
        bool closed = false, playing = false;
        int play = 0;                       // Play() calls so far
        bool ready = false;                 // `pixels` waits to be taken
        int readyPlay = 0;
        int w = 0, h = 0;
        ComPtr<IMFSample> sample;           // the frame, as decoded
        LONG stride = 0;
        int rows = 0;                       // of brightness, those not to be seen too
        bool bt709 = true, full = false;
    };

    // The colors between the samples (one for each four pixels) are blended, as a graphics card does.
    void Nv12ToBgra(const uint8_t* y, const uint8_t* uv, ptrdiff_t stride, int w, int h, bool bt709, bool full, uint8_t* to)
    {
        // Fixed point, 13 bits after the point.
        const double kr = bt709 ? 0.2126 : 0.299, kb = bt709 ? 0.0722 : 0.114, kg = 1 - kr - kb;
        const double ys = full ? 1.0 : 255.0 / 219.0, cs = full ? 1.0 : 255.0 / 224.0;
        auto fix = [](double v) { return (short)(v * 8192 + (v < 0 ? -0.5 : 0.5)); };
        const short cy = fix(ys), rv = fix(2 * (1 - kr) * cs), gu = fix(-2 * kb * (1 - kb) / kg * cs), gv = fix(-2 * kr * (1 - kr) / kg * cs), bu = fix(2 * (1 - kb) * cs);
        const int off = full ? 0 : 16;
        const int cw = (w + 1) / 2, ch = (h + 1) / 2;
        // Colors of a row, at every pixel, four times as large (blended down two rows in quarters),
        // and then halved between columns: eight times.
        std::vector<short> u(cw + 2), v(cw + 2), us(w + 16), vs(w + 16);
        for (int r = 0; r < h; r++)
        {
            // (Each sample lies between two rows: three quarters of the nearer, one of the other.)
            const int near_ = r / 2, far_ = std::min(std::max((r & 1) ? near_ + 1 : near_ - 1, 0), ch - 1);
            const uint8_t *a = uv + near_ * stride, *b = uv + far_ * stride;
            for (int i = 0; i < cw; i++)
            {
                u[i] = (short)(3 * a[2 * i] + b[2 * i] - 512);
                v[i] = (short)(3 * a[2 * i + 1] + b[2 * i + 1] - 512);
            }
            u[cw] = u[cw - 1];
            v[cw] = v[cw - 1];
            // (And on every other column: MPEG's place for them.)
            for (int i = 0; i < cw; i++)
            {
                us[2 * i] = (short)(2 * u[i]);
                us[2 * i + 1] = (short)(u[i] + u[i + 1]);
                vs[2 * i] = (short)(2 * v[i]);
                vs[2 * i + 1] = (short)(v[i] + v[i + 1]);
            }
            const uint8_t* line = y + r * stride;
            uint8_t* out = to + (size_t)r * w * 4;
            // Brightness is eight times as large as well: a product's high half is then the value,
            // 13 + 3 - 16 = 0 bits after the point. (Rounded: one more bit is kept for it.)
            const __m128i zero = _mm_setzero_si128(), o = _mm_set1_epi16((short)off), all = _mm_set1_epi8(-1), half = _mm_set1_epi16(1);
            const __m128i mcy = _mm_set1_epi16(cy), mrv = _mm_set1_epi16(rv), mgu = _mm_set1_epi16(gu), mgv = _mm_set1_epi16(gv), mbu = _mm_set1_epi16(bu);
            int x = 0;
            auto one = [&](int x)
            {
                const int l = (line[x] - off) * 16 * cy;
                auto c = [&](int k) { return (uint8_t)std::min(255, std::max(0, (l + k * 2 + 65536) >> 17)); };
                out[4 * x] = c(us[x] * bu);
                out[4 * x + 1] = c(us[x] * gu + vs[x] * gv);
                out[4 * x + 2] = c(vs[x] * rv);
                out[4 * x + 3] = 255;
            };
            for (; x + 8 <= w; x += 8)
            {
                const __m128i l8 = _mm_unpacklo_epi8(_mm_loadl_epi64((const __m128i*)(line + x)), zero);
                const __m128i l = _mm_mulhi_epi16(_mm_slli_epi16(_mm_sub_epi16(l8, o), 4), mcy);
                const __m128i cu = _mm_slli_epi16(_mm_loadu_si128((const __m128i*)(us.data() + x)), 1), cv = _mm_slli_epi16(_mm_loadu_si128((const __m128i*)(vs.data() + x)), 1);
                auto fin = [&](__m128i s) { return _mm_srai_epi16(_mm_add_epi16(s, half), 1); };
                const __m128i B = fin(_mm_add_epi16(l, _mm_mulhi_epi16(cu, mbu)));
                const __m128i G = fin(_mm_add_epi16(l, _mm_add_epi16(_mm_mulhi_epi16(cu, mgu), _mm_mulhi_epi16(cv, mgv))));
                const __m128i R = fin(_mm_add_epi16(l, _mm_mulhi_epi16(cv, mrv)));
                const __m128i b8 = _mm_packus_epi16(B, B), g8 = _mm_packus_epi16(G, G), r8 = _mm_packus_epi16(R, R);
                const __m128i bg = _mm_unpacklo_epi8(b8, g8), ra = _mm_unpacklo_epi8(r8, all);
                _mm_storeu_si128((__m128i*)(out + 4 * x), _mm_unpacklo_epi16(bg, ra));
                _mm_storeu_si128((__m128i*)(out + 4 * x + 16), _mm_unpackhi_epi16(bg, ra));
            }
            for (; x < w; x++) one(x);
        }
    }

    namespace
    {
        // The clip opened: its decoder, giving NV12.
        struct Reader
        {
            ComPtr<IMFSourceReader> r;
            int w = 0, h = 0;
            LONG stride = 0;
            LONGLONG step = 333'333;                        // from a frame to the next (100 ns)
            bool bt709 = true, full = false;

            HRESULT Format()
            {
                ComPtr<IMFMediaType> t;
                HRESULT hr = r->GetCurrentMediaType((DWORD)MF_SOURCE_READER_FIRST_VIDEO_STREAM, &t);
                if (FAILED(hr)) return hr;
                UINT32 fw = 0, fh = 0;
                if (FAILED(hr = MFGetAttributeSize(t.Get(), MF_MT_FRAME_SIZE, &fw, &fh))) return hr;
                // (What is to be seen of it: a decoder's rows can be more, 720 made 736.)
                MFVideoArea area{};
                if (SUCCEEDED(t->GetBlob(MF_MT_MINIMUM_DISPLAY_APERTURE, (UINT8*)&area, sizeof(area), nullptr)) && area.Area.cx > 0 && area.Area.cy > 0)
                    w = area.Area.cx, h = area.Area.cy;
                else
                    w = (int)fw, h = (int)fh;
                rows = (int)fh;
                stride = (LONG)MFGetAttributeUINT32(t.Get(), MF_MT_DEFAULT_STRIDE, fw);
                const UINT32 m = MFGetAttributeUINT32(t.Get(), MF_MT_YUV_MATRIX, MFVideoTransferMatrix_Unknown);
                bt709 = m == MFVideoTransferMatrix_Unknown ? h >= 720 : m != MFVideoTransferMatrix_BT601;
                UINT32 num = 0, den = 0;
                if (SUCCEEDED(MFGetAttributeRatio(t.Get(), MF_MT_FRAME_RATE, &num, &den)) && num && den)
                    step = std::clamp<LONGLONG>(10'000'000LL * den / num, 80'000, 5'000'000);
                full = MFGetAttributeUINT32(t.Get(), MF_MT_VIDEO_NOMINAL_RANGE, 0) == MFNominalRange_0_255;
                return w > 0 && h > 0 && w <= 4096 && h <= 4096 && stride >= w ? S_OK : MF_E_INVALIDMEDIATYPE;
            }

            HRESULT Open(const std::wstring& file)
            {
                ComPtr<IMFAttributes> a;
                HRESULT hr = MFCreateAttributes(&a, 2);
                if (SUCCEEDED(hr)) hr = a->SetUINT32(MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, FALSE);
                // (Else the decoder keeps some 60 frames ready: 100 MB more. Each frame's own time is
                // wrong with it, so they are counted: `Run`.)
                if (SUCCEEDED(hr)) hr = a->SetUINT32(MF_LOW_LATENCY, TRUE);
                if (SUCCEEDED(hr)) hr = MFCreateSourceReaderFromURL(file.c_str(), a.Get(), &r);
                if (FAILED(hr)) return hr;
                ComPtr<IMFMediaType> t;
                if (FAILED(hr = MFCreateMediaType(&t))) return hr;
                t->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
                t->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_NV12);
                if (FAILED(hr = r->SetCurrentMediaType((DWORD)MF_SOURCE_READER_FIRST_VIDEO_STREAM, nullptr, t.Get()))) return hr;
                // One thread: these are small and simple pictures.
                ComPtr<ICodecAPI> c;
                if (SUCCEEDED(r->GetServiceForStream((DWORD)MF_SOURCE_READER_FIRST_VIDEO_STREAM, GUID_NULL, IID_PPV_ARGS(&c))))
                {
                    VARIANT v;
                    VariantInit(&v);
                    v.vt = VT_UI4;
                    v.ulVal = 1;
                    c->SetValue(&CODECAPI_AVDecNumWorkerThreads, &v);
                }
                return Format();
            }

            // The next frame; S_FALSE at the end.
            HRESULT Next(ComPtr<IMFSample>& s)
            {
                for (;;)
                {
                    DWORD flags = 0;
                    LONGLONG at = 0;
                    HRESULT hr = r->ReadSample((DWORD)MF_SOURCE_READER_FIRST_VIDEO_STREAM, 0, nullptr, &flags, &at, s.ReleaseAndGetAddressOf());
                    if (FAILED(hr)) return hr;
                    if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED)
                        if (FAILED(hr = Format())) return hr;
                    if (s) return S_OK;
                    if (flags & MF_SOURCE_READERF_ENDOFSTREAM) return S_FALSE;
                }
            }

            HRESULT Rewind()
            {
                PROPVARIANT v{};
                v.vt = VT_I8;
                return r->SetCurrentPosition(GUID_NULL, v);
            }

            int rows = 0;
        };

        // A decoded frame as BGRA.
        bool Colors(ClipPlayer::Shared const& m, uint8_t* to)
        {
            ComPtr<IMFMediaBuffer> b;
            if (FAILED(m.sample->GetBufferByIndex(0, &b))) return false;
            ComPtr<IMF2DBuffer> d2;
            BYTE* p = nullptr;
            if (SUCCEEDED(b.As(&d2)))
            {
                LONG pitch = 0;
                if (FAILED(d2->Lock2D(&p, &pitch))) return false;
                if (pitch >= m.w) Nv12ToBgra(p, p + (size_t)pitch * m.rows, pitch, m.w, m.h, m.bt709, m.full, to);
                d2->Unlock2D();
                return pitch >= m.w;
            }
            DWORD len = 0;
            if (FAILED(b->Lock(&p, nullptr, &len))) return false;
            const bool all = len >= (size_t)m.stride * m.rows * 3 / 2;
            if (all) Nv12ToBgra(p, p + (size_t)m.stride * m.rows, m.stride, m.w, m.h, m.bt709, m.full, to);
            b->Unlock();
            return all;
        }

        void Run(std::shared_ptr<ClipPlayer::Shared> m)
        {
            using clock = std::chrono::steady_clock;
            // Windows' N editions have no Media Foundation: the pictures stay still there. (Loaded
            // here first: a delay-loaded function that is not there ends the process.)
            for (auto dll : { L"mfplat.dll", L"mfreadwrite.dll" })
                if (!LoadLibraryExW(dll, nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32))
                    return Log(L"settings: no clips: Windows has no %s", dll);
            struct Ended
            {
                bool com = SUCCEEDED(CoInitializeEx(nullptr, COINIT_MULTITHREADED));
                bool mf = SUCCEEDED(MFStartup(MF_VERSION, MFSTARTUP_LITE));
                ~Ended() { if (mf) MFShutdown(); if (com) CoUninitialize(); }
            } ended;
            Reader r;
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            HRESULT hr = r.Open(m->file);
            ComPtr<IMFSample> s;
            int play = 0;
            clock::time_point from{};
            LONGLONG shown = 0;         // frames since `from`
            bool begun = false;         // some of this round was read
            while (SUCCEEDED(hr))
            {
                {
                    std::unique_lock<std::mutex> l(m->lock);
                    m->wake.wait(l, [&] { return m->closed || m->playing; });
                    if (m->closed) return;
                    if (play != m->play)
                    {
                        play = m->play;
                        l.unlock();
                        if (begun && FAILED(hr = r.Rewind())) break;
                        from = clock::now();
                        shown = 0;
                        begun = false;
                    }
                }
                if (IsIconic(m->window))
                {
                    std::unique_lock<std::mutex> l(m->lock);
                    m->wake.wait_for(l, std::chrono::milliseconds(250), [&] { return m->closed; });
                    if (m->closed) return;
                    from += std::chrono::milliseconds(250);
                    continue;
                }
                hr = r.Next(s);
                if (FAILED(hr)) break;
                if (hr == S_FALSE)
                {
                    // Round again, right after its last frame.
                    if (!begun) { hr = MF_E_INVALID_STREAM_DATA; break; }
                    begun = false;
                    if (FAILED(hr = r.Rewind())) break;
                    continue;
                }
                begun = true;
                std::unique_lock<std::mutex> l(m->lock);
                auto due = from + std::chrono::microseconds(shown++ * r.step / 10);
                // (Held up, by a busy PC or while it was paused: it goes on from here, not faster.)
                if (auto now = clock::now(); now > due + std::chrono::milliseconds(150)) from += now - due, due = now;
                if (m->wake.wait_until(l, due, [&] { return m->closed || !m->playing || m->play != play; }))
                {
                    if (m->closed) return;
                    if (m->play != play || !m->playing) continue;
                }
                const bool tell = !m->ready;
                m->sample = std::move(s);
                m->w = r.w;
                m->h = r.h;
                m->stride = r.stride;
                m->rows = r.rows;
                m->bt709 = r.bt709;
                m->full = r.full;
                m->ready = true;
                m->readyPlay = play;
                l.unlock();
                if (tell) m->frame();
            }
            Log(L"settings: clip %s: 0x%08X", m->file.c_str(), (unsigned)hr);
            std::lock_guard<std::mutex> l(m->lock);
            m->sample.Reset();
        }
    }

    ClipPlayer::ClipPlayer(std::shared_ptr<Shared> s) : m_(std::move(s)) {}
    ClipPlayer::~ClipPlayer() { Close(); }

    std::shared_ptr<ClipPlayer> ClipPlayer::Open(const std::wstring& file, HWND window, std::function<void()> frame)
    {
        auto s = std::make_shared<Shared>();
        s->file = file;
        s->window = window;
        s->frame = std::move(frame);
        try { std::thread([s] { Run(s); }).detach(); }
        catch (std::system_error const&) { return nullptr; }
        return std::shared_ptr<ClipPlayer>(new ClipPlayer(s));
    }

    void ClipPlayer::Play()
    {
        { std::lock_guard<std::mutex> l(m_->lock); m_->playing = true; m_->play++; m_->ready = false; }
        m_->wake.notify_all();
    }

    void ClipPlayer::Pause()
    {
        { std::lock_guard<std::mutex> l(m_->lock); m_->playing = false; }
        m_->wake.notify_all();
    }

    void ClipPlayer::Close()
    {
        { std::lock_guard<std::mutex> l(m_->lock); m_->closed = true; m_->playing = false; m_->sample.Reset(); }
        m_->wake.notify_all();
    }

    bool ClipPlayer::Take(uint8_t* to, size_t bytes, int& play)
    {
        std::lock_guard<std::mutex> l(m_->lock);
        if (!m_->ready) return false;
        m_->ready = false;
        play = m_->readyPlay;
        const bool given = !m_->closed && bytes == (size_t)m_->w * m_->h * 4 && Colors(*m_, to);
        m_->sample.Reset();
        return given;
    }

    void ClipPlayer::Size(int& w, int& h) const
    {
        std::lock_guard<std::mutex> l(m_->lock);
        w = m_->w;
        h = m_->h;
    }

    int ClipPlayer::Played() const
    {
        std::lock_guard<std::mutex> l(m_->lock);
        return m_->play;
    }
}
