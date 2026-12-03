# Кросс-сборка Джарвиса. Всё собирается в Docker, ни одной сборки на хосте.
#
# Цели (buildx):
#   linux-x64-artifacts   — jarvis-cli + библиотека audio.cpp;
#   linux-x64-gui         — jarvis (GUI) с системными библиотеками вывода;
#   linux-arm64-artifacts — jarvis-cli (кросс через cargo-zigbuild);
#   windows-x64-artifacts — jarvis-cli.exe (кросс через cargo-xwin, MSVC).
#
# macOS собирается нативно на runner'е (см. .github/workflows/build.yml):
# Docker не может легально собрать под Apple SDK без ручного SDK.
#
# Библиотека audio.cpp берётся из готовых релизов (linux/windows) или
# компилируется для ARM64 в своей стадии (готового ассета нет). Модель
# OmniVoice НЕ зашивается: ~1.3 ГБ качается приложением при первом запуске.
#
# Пример:
#   docker buildx build --target linux-x64-artifacts -o out/ -f docker/Dockerfile .
#   docker buildx build --platform linux/arm64 --target linux-arm64-artifacts -o out/ -f docker/Dockerfile .

# Версия audio.cpp: по умолчанию — последний релизный тег (CI передаёт
# явный AUDIOCPP_REF). Минимум — v0.9.7: там появились GigaAM-v4 (Zapformer)
# и стриминг OmniVoice через C API. Версия в коде не зашита.
ARG AUDIOCPP_REF=latest
ARG AUDIOCPP_MIN_VERSION=v0.9.7
# База переопределяется, если Docker Hub недоступен: в CI/локально можно
# подтянуть образ через зеркало и передать RUST_IMAGE=mirror.gcr.io/library/rust:1-slim-bookworm
ARG RUST_IMAGE=rust:1-slim-bookworm
# Slang SDK: uzu-engine на Linux/Windows включает Vulkan-бэкенд и компилирует
# шейдеры Slang прямо в build.rs. Без SDK сборка падает с «SLANG_INCLUDE_DIR,
# SLANG_DIR, or VULKAN_SDK must be set». Версия — как в CI самого uzu.
ARG SLANG_VERSION=2026.22.1

# ============================================================
# Общий строительный образ: rust + минимум системных библиотек
# ============================================================
FROM ${RUST_IMAGE} AS builder-base
ARG SLANG_VERSION
RUN apt-get update && apt-get install -y --no-install-recommends \
        pkg-config build-essential file curl ca-certificates unzip cmake perl git \
        libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libxcb1-dev \
        libfontconfig-dev libasound2-dev \
        libssl-dev \
        clang llvm lld libclang-dev \
    && rm -rf /var/lib/apt/lists/*
# Slang SDK (компилятор шейдеров) — build-зависимость uzu-engine для Vulkan.
# Готовый glibc-2.28-ассет совместим с Debian bookworm (glibc 2.36).
RUN mkdir -p /opt/slang \
    && curl -fsSL "https://github.com/shader-slang/slang/releases/download/v${SLANG_VERSION}/slang-${SLANG_VERSION}-linux-x86_64-glibc-2.28.tar.gz" \
       | tar -xz -C /opt/slang \
    && test -f /opt/slang/include/slang.h \
    && test -f /opt/slang/lib/libslang.so
ENV SLANG_DIR=/opt/slang
# libslang.so нужна самому build-скрипту uzu-engine во время cargo build:
# cargo запускает его как обычный бинарник и ищет .so через LD_LIBRARY_PATH.
ENV LD_LIBRARY_PATH=/opt/slang/lib
WORKDIR /src

# Библиотека audio.cpp (C API) под linux-x64: собираем из исходников
# v0.9.7 — в релизе есть и GigaAM-v4, и стриминг OmniVoice.
FROM builder-base AS audiocpp-lib-linux-x64
ARG AUDIOCPP_REF
ARG AUDIOCPP_MIN_VERSION
# Готовая библиотека из релиза audio.cpp: компиляция C++ в образе
# занимает полчаса, prebuilt-ассет — минуту. В ассете вшиты и спеки
# нужных семейств моделей (gigaam_asr, omnivoice).
RUN mkdir -p /opt/audiocpp \
    && REF="${AUDIOCPP_REF}" \
    && if [ "$REF" = "latest" ]; then \
         REF="$(git ls-remote --tags --refs https://github.com/0xShug0/audio.cpp | awk -F/ '{print $NF}' | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -1)"; \
       fi \
    && echo "audio.cpp: $REF" \
    && curl -sL -o /tmp/audiocpp.tar.gz \
         "https://github.com/0xShug0/audio.cpp/releases/download/${REF}/audio-${REF}-lib-ubuntu-x64-cpu-portable.tar.gz" \
    && tar -xzf /tmp/audiocpp.tar.gz -C /opt/audiocpp \
    && ls -R /opt/audiocpp

# Prebuilt-библиотека audio.cpp под windows-x64 (zip с audiocpp.dll+.lib).
FROM builder-base AS audiocpp-lib-windows-x64
ARG AUDIOCPP_REF
ARG AUDIOCPP_MIN_VERSION
RUN REF="${AUDIOCPP_REF}" \
    && if [ "$REF" = "latest" ]; then \
         REF="$(git ls-remote --tags --refs https://github.com/0xShug0/audio.cpp | awk -F/ '{print $NF}' | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -1)"; \
       fi \
    && echo "audio.cpp: $REF" \
    && mkdir -p /opt/audiocpp \
    && curl -sL -o /tmp/lib.zip \
        "https://github.com/0xShug0/audio.cpp/releases/download/${REF}/audio-${REF}-lib-windows-x64-cpu-portable.zip" \
    && unzip -o /tmp/lib.zip -d /opt/audiocpp \
    && rm /tmp/lib.zip

# Библиотека audio.cpp под ARM64: готового релиза нет — собираем из исходников.
# GGML_NATIVE=OFF: generic-ядро, совместимое с любым ARM64.
FROM --platform=linux/arm64 debian:bookworm-slim AS audiocpp-arm64
ARG AUDIOCPP_REF
ARG AUDIOCPP_MODELS=gigaam_asr,omnivoice
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential cmake curl ca-certificates git perl clang \
    && rm -rf /var/lib/apt/lists/*
RUN git clone --quiet https://github.com/0xShug0/audio.cpp /src/audio.cpp \
    && cd /src/audio.cpp \
    && REF="${AUDIOCPP_REF}" \
    && if [ "$REF" = "latest" ]; then \
         REF="$(git ls-remote --tags --refs origin | awk -F/ '{print $NF}' | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -1)"; \
       fi \
    && echo "audio.cpp: $REF" \
    && git checkout --quiet "$REF"
RUN CC=clang CXX=clang++ cmake -S /src/audio.cpp -B /src/audio.cpp/build -DCMAKE_BUILD_TYPE=Release \
        -DAUDIOCPP_BUILD_C_API=ON -DENGINE_ENABLE_OPENMP=OFF -DGGML_NATIVE=OFF \
        -DAUDIOCPP_MODEL_SET=custom -DAUDIOCPP_MODELS=${AUDIOCPP_MODELS} \
    && cmake --build /src/audio.cpp/build --target audiocpp -j "$(nproc)" \
    && mkdir -p /opt/audiocpp/libs /opt/audiocpp/include \
    && find /src/audio.cpp/build -name 'libaudiocpp.so*' -exec cp {} /opt/audiocpp/libs/ \; \
    && cp /src/audio.cpp/include/audiocpp.h /opt/audiocpp/include/

# arm64-системные библиотеки Debian (ALSA и соседи jarvis-cli): берём из
# настоящего arm64-образа — надёжнее, чем угадывать URL .deb.
FROM --platform=linux/arm64 debian:bookworm-slim AS debian-arm64
RUN apt-get update && apt-get install -y --no-install-recommends \
        libasound2 libasound2-dev \
        libssl-dev libstdc++6 libatomic1 \
    && rm -rf /var/lib/apt/lists/*

# ============================================================
# Linux x64: нативная сборка jarvis-cli + jarvis (GUI)
# ============================================================
FROM builder-base AS builder-linux-x64
COPY --from=audiocpp-lib-linux-x64 /opt/audiocpp /opt/audiocpp
ENV AUDIOCPP_LIB_DIR=/opt/audiocpp
COPY . .
RUN cargo build --release -p jarvis -p jarvis-cli

# Артефакт CLI: бинарник + библиотека. Без GUI-зависимостей.
#
# scratch, а не debian-slim: buildx с `outputs: type=local` экспортирует
# весь rootfs образа, и в out/ попадали root-only каталоги базовой системы
# (/var/lock/lvm) — upload-artifact падал с EACCES. rpath $ORIGIN уже
# прописан build.rs, поэтому соседняя libaudiocpp.so находится и без env.
FROM scratch AS linux-x64-artifacts
COPY --from=builder-linux-x64 /src/target/release/jarvis-cli /app/jarvis-cli
COPY --from=audiocpp-lib-linux-x64 /opt/audiocpp/libs/ /app/

# Артефакт GUI: glibc + системные библиотеки ввода/вывода GPUI.
FROM debian:bookworm-slim AS linux-x64-gui
RUN apt-get update && apt-get install -y --no-install-recommends \
        libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libxcb1 \
        libfontconfig1 libasound2 libudev1 \
        libx11-6 libx11-xcb1 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder-linux-x64 /src/target/release/jarvis /app/jarvis
COPY --from=audiocpp-lib-linux-x64 /opt/audiocpp/ /app/audiocpp/
ENV LD_LIBRARY_PATH=/app/audiocpp/libs:/app
WORKDIR /app
CMD ["/app/jarvis"]

# ============================================================
# Linux ARM64: кросс-сборка jarvis-cli через cargo-zigbuild.
# Линкуем против настоящих arm64-библиотек Debian (ALSA).
# ============================================================
FROM builder-base AS builder-linux-arm64
# cargo-zigbuild — только фронтенд: сам zig он не ставит (ошибка «Failed
# to find zig»). Берём тулчейн из PyPI и кладём обёртку `python-zig` в PATH
# под именем zig: cargo-zigbuild ищет именно его.
RUN apt-get update && apt-get install -y --no-install-recommends python3 python3-pip \
    && rm -rf /var/lib/apt/lists/* \
    && pip3 install --no-cache-dir --break-system-packages ziglang \
    && ln -sf "$(command -v python-zig)" /usr/local/bin/zig \
    && cargo install --locked cargo-zigbuild \
    && rustup target add aarch64-unknown-linux-gnu \
    && zig version \
    && cargo zigbuild --help >/dev/null \
    && mkdir -p /opt/arm64-libs
COPY --from=debian-arm64 /usr/lib/aarch64-linux-gnu/libasound.so.2 /opt/arm64-libs/
COPY --from=debian-arm64 /usr/lib/aarch64-linux-gnu/libasound.so /opt/arm64-libs/
# OpenSSL arm64: speakrs и uzu тянут native-tls, а openssl-sys ищет
# библиотеку целевой архитектуры через pkg-config.
COPY --from=debian-arm64 /usr/lib/aarch64-linux-gnu/libssl.so* /opt/arm64-libs/
COPY --from=debian-arm64 /usr/lib/aarch64-linux-gnu/libcrypto.so* /opt/arm64-libs/
COPY --from=debian-arm64 /usr/lib/aarch64-linux-gnu/pkgconfig /opt/arm64-sysroot/usr/lib/aarch64-linux-gnu/pkgconfig
COPY --from=debian-arm64 /usr/include/openssl /opt/arm64-sysroot/usr/include/openssl
# Debian кладёт машинно-зависимые opensslconf.h/configuration.h в multiarch-
# каталог, а не в общий /usr/include/openssl. Без них openssl-sys не соберётся.
COPY --from=debian-arm64 /usr/include/aarch64-linux-gnu/openssl /opt/arm64-sysroot/usr/include/openssl
COPY --from=audiocpp-arm64 /opt/audiocpp /opt/audiocpp
ENV AUDIOCPP_LIB_DIR=/opt/audiocpp
ENV RUSTFLAGS="-L native=/opt/arm64-libs"
ENV PKG_CONFIG_PATH=/opt/arm64-sysroot/usr/lib/aarch64-linux-gnu/pkgconfig
ENV PKG_CONFIG_SYSROOT_DIR=/opt/arm64-sysroot
COPY . .
# .2.36 — glibc Debian 12: библиотеки sysroot собраны именно под неё, и без
# суффикса Zig линкует против 2.17, которой не хватает pthread/dl-символов.
RUN cargo zigbuild --release --target aarch64-unknown-linux-gnu.2.36 -p jarvis-cli

# scratch — по той же причине, что и у linux-x64-artifacts: экспорт полного
# rootfs Debian тянул root-only каталоги и ломал upload-artifact.
FROM scratch AS linux-arm64-artifacts
COPY --from=builder-linux-arm64 /src/target/aarch64-unknown-linux-gnu/release/jarvis-cli /app/jarvis-cli
# Библиотеки — рядом с бинарником: rpath $ORIGIN ищет их там, а не в
# вложенном audiocpp/libs (ENV из образа при type=local не сохраняется).
COPY --from=audiocpp-arm64 /opt/audiocpp/libs/ /app/
# libaudiocpp под zig линкуется с libatomic — в slim её нет.
COPY --from=debian-arm64 /usr/lib/aarch64-linux-gnu/libatomic.so.1 /app/

# ============================================================
# Windows x64: кросс-сборка jarvis-cli через cargo-xwin (MSVC-таргет).
# GUI под Windows кроссом из Linux не собираем: GPUI тянет D3D11-линковку
# из полного SDK — цель отдельного этапа, не первого прогона.
# ============================================================
FROM builder-base AS builder-windows-x64
RUN cargo install cargo-xwin \
    && rustup target add x86_64-pc-windows-msvc
COPY --from=audiocpp-lib-windows-x64 /opt/audiocpp /opt/audiocpp
ENV AUDIOCPP_LIB_DIR=/opt/audiocpp
COPY . .
RUN cargo xwin build --release --target x86_64-pc-windows-msvc -p jarvis-cli

FROM scratch AS windows-x64-artifacts
COPY --from=builder-windows-x64 /src/target/x86_64-pc-windows-msvc/release/jarvis-cli.exe /jarvis-cli.exe
COPY --from=audiocpp-lib-windows-x64 /opt/audiocpp/libs/ /
