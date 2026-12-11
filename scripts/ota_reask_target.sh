#!/bin/bash
# OTA 重置工牌目标主机 (§六十八): 向 /target.txt 写入非法值 "ask",
# 工牌下次开机 → 自动 OTA 应用 → 重启 → read_target_valid()=false →
# 重新弹出 Mac/Windows 选择页, 用户选定后 /target.txt 持久化生效.
#
# 在 Mac 上运行 (需要 ssh tencent 权限):  bash scripts/ota_reask_target.sh
# 注意: 只动 target.txt 一个文件, 不重发固件; 与 ota_publish.sh 的版本计数器
# 会自动对齐 (回写 lele-voice/ota_version.txt).

set -e
HOST="${OTA_HOST:-tencent}"
DIR="${OTA_REMOTE_DIR:-/var/www/fw/lele-ota}"

# 1. 服务器上落 target.txt (内容 "ask", 无换行)
ssh "$HOST" "printf ask > $DIR/target.txt"

# 2. 取远端 manifest → 加 target.txt 条目 (crc32('ask')) → 版本 +1 → 推回
ssh "$HOST" "cat $DIR/manifest.json" > /tmp/lele-manifest.json
NEWV=$(python3 - <<'PY'
import json, zlib
m = json.load(open('/tmp/lele-manifest.json'))
m['v'] = int(m.get('v', 0)) + 1
m['files']['target.txt'] = zlib.crc32(b'ask') & 0xFFFFFFFF
json.dump(m, open('/tmp/lele-manifest.json', 'w'))
print(m['v'])
PY
)
scp -q /tmp/lele-manifest.json "$HOST:$DIR/manifest.json"

# 3. 回写仓库版本计数器, 防下次 ota_publish.sh 撞版本号
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
echo "$NEWV" > "$ROOT/ota_version.txt"

echo "✓ manifest v$NEWV 已发布 (仅新增 target.txt). 验证:"
curl -s "http://124.221.187.167:8090/lele-ota/manifest.json" | head -c 200; echo
echo "工牌下次开机: 屏显『发现新版本 v$NEWV, 升级中』→ 自动重启 → 弹出 Mac/Windows 选择页"
