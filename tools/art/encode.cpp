// Encode a clip for Settings with Windows' own H.264 encoder: raw BGR frames on the standard input,
// an .mp4 out. Built by gallery.py.
//
//     encode OUT.mp4 WIDTH HEIGHT FPS QUALITY(1-100)
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <codecapi.h>
#include <strmif.h>
#include <wrl/client.h>
#include <algorithm>
#include <cstdio>
#include <vector>
#include <fcntl.h>
#include <io.h>
#pragma comment(lib, "mfplat")
#pragma comment(lib, "mfreadwrite")
#pragma comment(lib, "mfuuid")
#pragma comment(lib, "ole32")
#pragma comment(lib, "oleaut32")
using Microsoft::WRL::ComPtr;

#define OK(x) do { HRESULT hr_ = (x); if (FAILED(hr_)) { fprintf(stderr, "%s: 0x%08lX\n", #x, (unsigned long)hr_); return 1; } } while (0)

static BYTE Byte(int v) { return (BYTE)std::clamp(v, 0, 255); }

int wmain(int n, wchar_t** a)
{
    if (n != 6) return 2;
    const UINT32 w = _wtoi(a[2]), h = _wtoi(a[3]), fps = _wtoi(a[4]), quality = _wtoi(a[5]);
    OK(CoInitializeEx(nullptr, COINIT_MULTITHREADED));
    OK(MFStartup(MF_VERSION));
    auto type = [&](GUID sub, ComPtr<IMFMediaType>& t)
    {
        OK(MFCreateMediaType(&t));
        OK(t->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
        OK(t->SetGUID(MF_MT_SUBTYPE, sub));
        OK(t->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive));
        OK(MFSetAttributeSize(t.Get(), MF_MT_FRAME_SIZE, w, h));
        OK(MFSetAttributeRatio(t.Get(), MF_MT_FRAME_RATE, fps, 1));
        OK(MFSetAttributeRatio(t.Get(), MF_MT_PIXEL_ASPECT_RATIO, 1, 1));
        return 0;
    };
    ComPtr<IMFMediaType> out, in;
    if (type(MFVideoFormat_H264, out) || type(MFVideoFormat_NV12, in)) return 1;
    OK(out->SetUINT32(MF_MT_AVG_BITRATE, 1'000'000)); // (the quality below decides)
    OK(out->SetUINT32(MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main));
    ComPtr<IMFAttributes> opts;
    OK(MFCreateAttributes(&opts, 4));
    OK(opts->SetUINT32(MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, FALSE)); // the same result on every PC
    ComPtr<IMFSinkWriter> writer;
    OK(MFCreateSinkWriterFromURL(a[1], nullptr, opts.Get(), &writer));
    DWORD stream = 0;
    OK(writer->AddStream(out.Get(), &stream));
    ComPtr<IMFAttributes> enc;
    OK(MFCreateAttributes(&enc, 4));
    OK(enc->SetUINT32(CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_Quality));
    OK(enc->SetUINT32(CODECAPI_AVEncCommonQuality, quality));
    OK(enc->SetUINT32(CODECAPI_AVEncMPVGOPSize, fps * 10));
    OK(writer->SetInputMediaType(stream, in.Get(), enc.Get()));
    OK(writer->BeginWriting());
    _setmode(_fileno(stdin), _O_BINARY);
    std::vector<BYTE> bgr(w * h * 3);
    for (LONGLONG f = 0; fread(bgr.data(), 1, bgr.size(), stdin) == bgr.size(); f++)
    {
        ComPtr<IMFMediaBuffer> buffer;
        OK(MFCreateMemoryBuffer(w * h * 3 / 2, &buffer));
        BYTE* to = nullptr;
        OK(buffer->Lock(&to, nullptr, nullptr));
        // BT.601, 16 to 235: what Settings' player expects (Clip.cpp).
        for (UINT32 y = 0; y < h; y++)
            for (UINT32 x = 0; x < w; x++)
            {
                const BYTE* p = &bgr[(y * w + x) * 3];
                to[y * w + x] = Byte((66 * p[2] + 129 * p[1] + 25 * p[0] + 128 + 16 * 256) >> 8);
            }
        for (UINT32 y = 0; y < h / 2; y++)
            for (UINT32 x = 0; x < w / 2; x++)
            {
                int c[3] = {};
                for (int k = 0; k < 4; k++)
                    for (int i = 0; i < 3; i++) c[i] += bgr[((y * 2 + k / 2) * w + x * 2 + k % 2) * 3 + i];
                BYTE* uv = to + w * h + y * w + x * 2;
                uv[0] = Byte((-38 * c[2] - 74 * c[1] + 112 * c[0] + 512 + 128 * 1024) >> 10);
                uv[1] = Byte((112 * c[2] - 94 * c[1] - 18 * c[0] + 512 + 128 * 1024) >> 10);
            }
        OK(buffer->Unlock());
        OK(buffer->SetCurrentLength(w * h * 3 / 2));
        ComPtr<IMFSample> sample;
        OK(MFCreateSample(&sample));
        OK(sample->AddBuffer(buffer.Get()));
        OK(sample->SetSampleTime(f * 10'000'000 / fps));
        OK(sample->SetSampleDuration(10'000'000 / fps));
        OK(writer->WriteSample(stream, sample.Get()));
    }
    OK(writer->Finalize());
    MFShutdown();
    return 0;
}
