# The test box of every suite built on suites/plain.py. Tools only: no exercise and no answer is ever part of it.
FROM python:3.12-slim-bookworm

RUN apt-get update && apt-get install -y --no-install-recommends \
       gcc g++ libc6-dev libssl-dev libboost-dev openjdk-17-jdk-headless socat curl unzip \
    && rm -rf /var/lib/apt/lists/* && pip install --no-cache-dir pytest==8.3.4 pytest-timeout==2.3.1

RUN mkdir /opt/jars && cd /opt/jars \
    && curl -fsSLO https://repo1.maven.org/maven2/junit/junit/4.13.2/junit-4.13.2.jar \
    && curl -fsSLO https://repo1.maven.org/maven2/org/hamcrest/hamcrest-core/1.3/hamcrest-core-1.3.jar \
    && echo "8e495b634469d64fb8acfa3495a065cbacc8a0fff55ce1e31007be4c16dc57d3  junit-4.13.2.jar" > sums \
    && echo "66fdef91e9739348df7a096aa384a5685f4e875584cce89386a7a47251c4d8e9  hamcrest-core-1.3.jar" >> sums \
    && sha256sum -c sums && rm sums

RUN cd /tmp && curl -fsSLO https://github.com/JetBrains/kotlin/releases/download/v2.0.21/kotlin-compiler-2.0.21.zip \
    && echo "0352c0a45bd22f80f6b26e485cd04da8047baa5de54865281fb9f89a4a7bcf2a  kotlin-compiler-2.0.21.zip" \
       | sha256sum -c - && unzip -q kotlin-compiler-2.0.21.zip -d /opt && rm kotlin-compiler-2.0.21.zip

ENV PATH=/opt/kotlinc/bin:$PATH HOME=/tmp/home PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
WORKDIR /tmp
