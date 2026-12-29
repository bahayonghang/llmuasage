#include "etw.hpp"
#include <dcomp.h>
#include <dxgi1_3.h>
#include <d3d11.h>

#include <wrl/client.h>
using Microsoft::WRL::ComPtr;
#define OK(x)                                                                                          \
    do {                                                                                               \
        auto hr = (x);                                                                                 \
        if (FAILED(hr)) {                                                                              \
            printf("Line %d HR=%08lx\n", __LINE__, hr);                                                \
            return 1;                                                                                  \
        }                                                                                              \
    } while (0)
static void wait_ms(int n) {
    auto until = GetTickCount64() + n;
    while (GetTickCount64() < until) {
        MSG msg;
        while (PeekMessage(&msg, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessage(&msg);
        }
        Sleep(1);
    }
}
int main() {
    LARGE_INTEGER freq;
    QueryPerformanceFrequency(&freq);
    printf("freq=%lld\n", freq.QuadPart);
    HWND wnd = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                               L"STATIC", L"Synthetic Test", WS_POPUP, -100, -100, 40, 40, nullptr,
                               nullptr, GetModuleHandleW(nullptr), nullptr);
    if (!wnd)
        return 2;
    ComPtr<ID3D11Device> dev;
    ComPtr<ID3D11DeviceContext> ctx;
    OK(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                         nullptr, 0, D3D11_SDK_VERSION, &dev, nullptr, &ctx));
    ComPtr<IDXGIDevice> dx;
    OK(dev.As(&dx));
    ComPtr<IDXGIFactory2> f;
    OK(CreateDXGIFactory1(IID_PPV_ARGS(&f)));
    DXGI_SWAP_CHAIN_DESC1 desc{};
    desc.Width = 40;
    desc.Height = 40;
    desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    desc.BufferCount = 3;
    desc.Scaling = DXGI_SCALING_STRETCH;
    desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
    desc.AlphaMode = DXGI_ALPHA_MODE_PREMULTIPLIED;
    ComPtr<IDXGISwapChain1> chain;
    OK(f->CreateSwapChainForComposition(dev.Get(), &desc, nullptr, &chain));
    ComPtr<IDCompositionDevice> comp;
    OK(DCompositionCreateDevice(dx.Get(), IID_PPV_ARGS(&comp)));
    ComPtr<IDCompositionTarget> target;
    ComPtr<IDCompositionVisual> visual;
    OK(comp->CreateTargetForHwnd(wnd, FALSE, &target));
    OK(comp->CreateVisual(&visual));
    OK(visual->SetContent(chain.Get()));
    OK(target->SetRoot(visual.Get()));
    OK(comp->Commit());
    ComPtr<ID3D11Texture2D> texture;
    OK(chain->GetBuffer(0, IID_PPV_ARGS(&texture)));
    ComPtr<ID3D11RenderTargetView> view;
    OK(dev->CreateRenderTargetView(texture.Get(), nullptr, &view));
    printf("SYNTHETIC_READY tid=%lu\n", GetCurrentThreadId());
    fflush(stdout);
    char line[32];
    if (!fgets(line, sizeof line, stdin))
        return 4;
    wait_ms(100);
    const int idle = 550;
    for (int i = 0; i < 12; ++i) {
        if (i == 10) {
            printf("idleStart %lld\n", stamp());
            wait_ms(idle);
            printf("idleEnd %lld\n", stamp());
        }
        float color[] = {.16f, .17f, i < 7 ? .21f : .24f, 1.f};
        ctx->ClearRenderTargetView(view.Get(), color);
        const auto a = stamp();
        auto hr = chain->Present(0, 0);
        const auto b = stamp();
        UINT n = 0;
        auto check = chain->GetLastPresentCount(&n);
        printf("call%d %lld %lld hr=%08lx countHR=%08lx n=%u\n", i, a, b, hr, check, n);
        wait_ms(i >= 8 && i <= 9 ? 1 : 35);
    }
    wait_ms(50);
    printf("SYNTHETIC_DONE\n");
    fflush(stdout);
    if (!fgets(line, sizeof line, stdin))
        return 4;
    DestroyWindow(wnd);
    return 0;
}
