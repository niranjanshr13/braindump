FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates xz-utils libgomp1 procps libdrm2 libdrm-amdgpu1 libpciaccess0 && rm -rf /var/lib/apt/lists/*
COPY lemonade-embeddable-2026.49.0-ubuntu-x64 /opt/lemonade
WORKDIR /opt/lemonade
EXPOSE 13334
CMD ["/opt/lemonade/lemond", "--host", "0.0.0.0", "--port", "13334"]
