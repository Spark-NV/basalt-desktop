# Aider's own benchmark image (aider/benchmark/Dockerfile), changed so that it runs without root and without internet:
# toolchains live outside /root and every library the exercises need is fetched here, at build time.
FROM buildpack-deps:jammy

RUN apt-get update && apt-get install -y software-properties-common cmake libboost-all-dev socat \
    && add-apt-repository -y ppa:deadsnakes/ppa && apt-get update \
    && apt-get install -y python3.11 python3.11-venv python3.11-dev python3-pip \
       ca-certificates-java openjdk-21-jdk libtbb-dev \
    && rm -rf /var/lib/apt/lists/*
RUN update-alternatives --install /usr/bin/python3 python3 /usr/bin/python3.11 1

RUN curl -fsSL https://golang.org/dl/go1.21.5.linux-amd64.tar.gz | tar -C /usr/local -xz

ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo GRADLE_USER_HOME=/opt/gradle
ENV PATH=/opt/cargo/bin:/usr/local/go/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal

RUN curl -fsSL https://deb.nodesource.com/setup_20.x | bash - && apt-get install -y nodejs \
    && rm -rf /var/lib/apt/lists/* && mkdir /npm-install && cd /npm-install && npm init -y \
    && npm install jest@29.7.0 @babel/core@7.25.2 @exercism/babel-preset-javascript@0.2.1 \
       @exercism/eslint-config-javascript@0.6.0 @types/jest@29.5.12 @types/node@20.12.12 \
       babel-jest@29.6.4 core-js@3.37.1 eslint@8.49.0

# Only dependency lists and a dummy test go in here: no exercise and no answer is ever part of the image.
ARG OWNER=1000:1000
COPY deps /deps
RUN mkdir -p /opt/gradle && echo 'org.gradle.daemon=false' > /opt/gradle/gradle.properties \
    && for d in /deps/rust/*/; do (cd "$d" && cargo fetch -q) || exit 1; done \
    && for d in /deps/java/*/; do (cd "$d" && sh ./gradlew -q test) || exit 1; done \
    && rm -rf /deps /opt/gradle/daemon && chown -R $OWNER /opt/cargo /opt/gradle

COPY aider /aider
# There is no git history here to read Aider's version from.
ENV SETUPTOOLS_SCM_PRETEND_VERSION=0.86.3
RUN chmod +x /aider/benchmark/*.sh && pip3 install --no-cache-dir --upgrade pip uv \
    && uv pip install --system --no-cache-dir -e '/aider[dev]' \
    && git config --system --add safe.directory '*'

ENV CARGO_NET_OFFLINE=true GOTOOLCHAIN=local GOFLAGS=-mod=mod GOPROXY=off HOME=/tmp/home \
    AIDER_DOCKER=1 AIDER_ANALYTICS=false LITELLM_LOCAL_MODEL_COST_MAP=True \
    PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
WORKDIR /aider
