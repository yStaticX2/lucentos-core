# Browser-Vorschau

Derselbe Code wie im System (Desktop aus `lucent-shell`, Einstellungs-App) als WebAssembly.

```bash
cd userspace && cargo build --release --target wasm32-unknown-unknown -p lucent-web
cp target/wasm32-unknown-unknown/release/lucent_web.wasm ../web-vorschau/
cp ../work/fonts/*.ttf ../web-vorschau/
```

Dann `web-vorschau/` über einen beliebigen Webserver ausliefern (fetch braucht http).
