// Kleines Windows-Testspiel: DirectX-11-Fenster, das die Farbe wechselt (prüft Wine, DXVK, Vulkan).
#define COBJMACROS
#include <windows.h>
#include <d3d11.h>
#include <stdio.h>
static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_DESTROY) { PostQuitMessage(0); return 0; }
    return DefWindowProcA(h, m, w, l);
}
int WINAPI WinMain(HINSTANCE inst, HINSTANCE p, LPSTR cmd, int show) {
    char path[MAX_PATH]; // Ergebnis neben die Programmdatei schreiben
    GetModuleFileNameA(NULL, path, sizeof path - 16);
    strcpy(strrchr(path, '\\') + 1, "ergebnis.txt");
    FILE *f = fopen(path, "w");
    WNDCLASSA wc = { .lpfnWndProc = proc, .hInstance = inst, .lpszClassName = "lucent" };
    RegisterClassA(&wc);
    int full = strstr(cmd, "voll") != NULL;
    int w = full ? GetSystemMetrics(SM_CXSCREEN) : 800, h = full ? GetSystemMetrics(SM_CYSCREEN) : 500;
    HWND win = CreateWindowA("lucent", "Testspiel", (full ? WS_POPUP : WS_OVERLAPPEDWINDOW) | WS_VISIBLE, 0, 0, w, h, NULL, NULL, inst, NULL);
    DXGI_SWAP_CHAIN_DESC sd = { .BufferDesc = { .Width = w, .Height = h, .Format = DXGI_FORMAT_R8G8B8A8_UNORM }, .SampleDesc = { 1, 0 },
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2, .OutputWindow = win, .Windowed = TRUE };
    IDXGISwapChain *sc; ID3D11Device *dev; ID3D11DeviceContext *ctx;
    HRESULT r = D3D11CreateDeviceAndSwapChain(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &sd, &sc, &dev, NULL, &ctx);
    if (f) { fprintf(f, "geraet=%08lx %dx%d\n", (unsigned long)r, w, h); fflush(f); }
    if (FAILED(r)) return 1;
    ID3D11Texture2D *bb; ID3D11RenderTargetView *rtv;
    IDXGISwapChain_GetBuffer(sc, 0, &IID_ID3D11Texture2D, (void **)&bb);
    ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)bb, NULL, &rtv);
    DWORD t0 = GetTickCount(); int n = 0;
    while (GetTickCount() - t0 < 45000) {
        MSG m;
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) { if (m.message == WM_QUIT) return 0; DispatchMessageA(&m); }
        float c[4] = { 0.1f, 0.8f, 0.3f, 1.0f };
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, c);
        r = IDXGISwapChain_Present(sc, 0, 0);
        if (++n == 30 && f) { fprintf(f, "bilder=30 present=%08lx\n", (unsigned long)r); fflush(f); }
    }
    if (f) { fprintf(f, "bilder=%d in 45 s\n", n); fclose(f); }
    return 0;
}
