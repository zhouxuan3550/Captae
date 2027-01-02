# whisper.cpp（whisper-cli）1.9.6

- 许可证：MIT，全文见 `LICENSE`（来自 https://github.com/ggml-org/whisper.cpp/blob/v1.9.6/LICENSE）
- Captae 以独立子进程方式调用 `whisper-cli` 做本机语音转文字（搭配按需下载的官方 GGML 模型），不链接它的代码
- macOS 安装包由 `scripts/fetch-sidecars.sh` 从官方源码包静态编译（`-DBUILD_SHARED_LIBS=OFF`，关闭 OpenMP / SDL2 / FFmpeg / CURL，仅动态依赖 macOS 系统库与框架，按 `MACOS_MIN=12.3` 编译）：
  - Apple Silicon（`arm64`）：开启 `-DGGML_METAL=ON -DGGML_METAL_EMBED_LIBRARY=ON -DGGML_ACCELERATE=ON -DGGML_NATIVE=OFF`，Metal 着色器直接内嵌在可执行文件内，开箱即用 GPU 加速；
  - Intel（`x86_64`）：`-DGGML_METAL=OFF -DGGML_ACCELERATE=ON -DGGML_NATIVE=OFF`。

| 平台 | 源码包 | SHA256 | 装好以后在 |
|---|---|---|---|
| macOS（arm64 / x86_64） | `https://github.com/ggml-org/whisper.cpp/archive/refs/tags/v1.9.6.tar.gz` | `7ab15dc88022d2425ad94dcffd8abbf1b6d7018089b4e48d6b40780738e0b445` | `Contents/MacOS/whisper-cli` |

- 上游仓库与发布页：https://github.com/ggml-org/whisper.cpp/releases/tag/v1.9.6
