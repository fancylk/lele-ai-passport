"""
CW2017 电量计 MicroPython 驱动 —— 语义逐条对齐官方 FoloToy bsp_battery.c (§七十补5).

旧版 (CW2015 通用写法) 与 CW2017 的三处不符, 即电量显示失真的根因:
  1. 漏写 80 字节电池 profile → 芯片按内部默认电芯参数算 SOC, 数值严重失真
     (官方每次开机校验/写入 万锂 500mAh profile2 XIL40X);
  2. VCELL 用 CW2015 系数 305µV/LSB, CW2017 实为 312.5µV/LSB (14bit);
  3. SOC 未就绪 (首次计算中/冷启动) 读到 0xFF, 被 min(100,…) 钳成假 100%.

寄存器: VERSION=0x00  VCELL=0x02  SOC=0x04(高字节=整数%, 低字节=1/256%)
        CONFIG=0x08 (0xF0=睡眠 / 0x30=复位态 / 0x00=激活)
        SOC_ALERT=0x0B (bit7=UPDATE_FLAG)  PROFILE=0x10 起 80 字节 (睡眠态才可写)
"""

from machine import Pin, I2C
from time import sleep_ms

# 万锂新能源 500mAh, profile2 / XIL40X / 2026-10-20 (官方 bsp_battery.c 同源字节)
_PROFILE = bytes((
    0x5A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xAF, 0xCA, 0xCA, 0xC0, 0xB4, 0xA8, 0xCB, 0xAA,
    0x9F, 0xCF, 0xB5, 0x8A, 0x70, 0x56, 0x4B, 0x40,
    0x34, 0x2B, 0x22, 0x55, 0x41, 0xD2, 0x30, 0xD7,
    0xC9, 0xBE, 0xAE, 0xC8, 0xAE, 0x97, 0x9D, 0x98,
    0x94, 0x9F, 0xB6, 0x89, 0x73, 0x65, 0x57, 0x49,
    0x3D, 0x50, 0x74, 0x87, 0xA3, 0x9B, 0x5E, 0x38,
    0x00, 0x00, 0xAB, 0x02, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x64, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xB7,
))

REG_VERSION, REG_VCELL, REG_SOC = 0x00, 0x02, 0x04
REG_CONFIG, REG_SOC_ALERT, REG_PROFILE = 0x08, 0x0B, 0x10
CONFIG_ACTIVE, CONFIG_RESTART, CONFIG_SLEEP = 0x00, 0x30, 0xF0
MV_MIN_PLAUSIBLE = 2500   # 供电中的板上 0mV 物理不可能, 低于此=尚未就绪


class BatteryGauge:
    def __init__(self, i2c=None, sda_pin=10, scl_pin=7, addr=0x63):
        self.addr = addr
        self.ready = False
        self._last_soc = None
        self._last_mv = None
        if i2c:
            self.i2c = i2c
        else:
            try:
                self.i2c = I2C(0, sda=Pin(sda_pin), scl=Pin(scl_pin), freq=100000)
            except Exception:
                self.i2c = None
        if not self.i2c:
            return
        try:
            self.i2c.readfrom_mem(addr, REG_VERSION, 1)   # 应答即芯片在位
            self.ready = True
        except Exception:
            self.ready = False
            return
        try:
            self._init_chip()
        except Exception:
            pass   # 初始化失败软降级: 照读芯片当前值, 运行期周期刷新自愈

    # --- 寄存器原语 ---
    def _rd(self, reg, n):
        return self.i2c.readfrom_mem(self.addr, reg, n)

    def _wr(self, reg, val):
        self.i2c.writeto_mem(self.addr, reg, bytes((val,)))

    def _mv_now(self):
        b = self._rd(REG_VCELL, 2)
        return (((b[0] << 8) | b[1]) & 0x3FFF) * 3125 // 10000   # 14bit, LSB=312.5µV

    def _cached(self):
        return (self._last_soc if self._last_soc is not None else 100,
                self._last_mv if self._last_mv is not None else 4000)

    # --- profile 管理 (官方 cw_profile_matches / cw_update_profile 语义) ---
    def _profile_matches(self):
        if not self._rd(REG_SOC_ALERT, 1)[0] & 0x80:
            return False
        return self._rd(REG_PROFILE, 80) == _PROFILE

    def _write_profile(self):
        """profile 必须在睡眠态逐字节写入, 读回校验后置 UPDATE_FLAG 再重启激活."""
        self._wr(REG_CONFIG, CONFIG_RESTART); sleep_ms(20)
        self._wr(REG_CONFIG, CONFIG_SLEEP); sleep_ms(10)
        for i in range(80):
            self._wr(REG_PROFILE + i, _PROFILE[i])
        if self._rd(REG_PROFILE, 80) != _PROFILE:
            return False
        self._wr(REG_SOC_ALERT, self._rd(REG_SOC_ALERT, 1)[0] | 0x80)
        self._wr(REG_CONFIG, CONFIG_RESTART); sleep_ms(20)
        self._wr(REG_CONFIG, CONFIG_ACTIVE); sleep_ms(10)
        return True

    def _init_chip(self):
        if self._profile_matches():
            # profile 已在位: 只确保激活态 (复位/睡眠态下 SOC 不会更新)
            if self._rd(REG_CONFIG, 1)[0] != CONFIG_ACTIVE:
                self._wr(REG_CONFIG, CONFIG_RESTART); sleep_ms(20)
                self._wr(REG_CONFIG, CONFIG_ACTIVE); sleep_ms(10)
        elif not self._write_profile():
            return
        for _ in range(20):   # 等首次 SOC 计算 (≤2s; 不就绪也放行, 运行期自愈)
            soc = self._rd(REG_SOC, 1)[0]
            mv = self._mv_now()
            if soc <= 100 and mv >= MV_MIN_PLAUSIBLE:
                self._last_soc, self._last_mv = soc, mv   # 开机首屏即真值
                break
            sleep_ms(100)

    def get_info(self):
        """返回 (soc%, mv). 读失败/SOC 未就绪(>100) → 上次成功值 (从未成功 100/4000 兼容旧约定)."""
        if not self.ready:
            return self._cached()
        try:
            soc = self._rd(REG_SOC, 1)[0]
            mv = self._mv_now()
        except Exception:
            return self._cached()
        if soc <= 100:        # >100 = 芯片未就绪 (0xFF), 不采信
            self._last_soc = soc
        if mv >= MV_MIN_PLAUSIBLE:
            self._last_mv = mv
        return self._cached()
