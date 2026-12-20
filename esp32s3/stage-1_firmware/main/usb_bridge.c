#include "usb_bridge.h"
#include "ble_provisioner.h"
#include "display_rpc.h"
#include "game_session.h"
#include "hw_attest.h"
#include "rtc_endpoint.h"

#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "esp_app_desc.h"
#include "esp_audio_dec.h"
#include "esp_audio_enc.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_private/usb_phy.h"
#include "esp_rom_sys.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "soc/rtc_cntl_reg.h"
#include "soc/soc.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "impl/esp_opus_dec.h"
#include "impl/esp_opus_enc.h"
#include "nvs.h"
#include "tusb.h"
#include "device/usbd_pvt.h"
#include "uac_config.h"
#include "uac_descriptors.h"
#include "usb_descriptors.h"

static const char *TAG = "usb_bridge";

#define SAMPLE_RATE_HZ   48000
#define FRAME_SAMPLES    960
#define MONO_PCM_BYTES   (FRAME_SAMPLES * 2)
#define STEREO_PCM_BYTES (FRAME_SAMPLES * 4)

// Power-of-2 lock-free SPSC ring buffers (ISR <-> audio_duplex_task, zero spinlocks)
#define SPK_RING_SIZE    32768U // 170.6 ms @ 48kHz stereo 16-bit
#define MIC_RING_SIZE    16384U // 170.6 ms @ 48kHz mono 16-bit

typedef struct {
    uint8_t *buf;
    uint32_t mask;
    volatile uint32_t wr;
    volatile uint32_t rd;
} spsc_rb_t;

static inline uint32_t spsc_used(const spsc_rb_t *rb)
{
    return rb->wr - rb->rd;
}

static inline uint32_t spsc_free(const spsc_rb_t *rb)
{
    return (rb->mask + 1U) - (rb->wr - rb->rd);
}

static inline void spsc_reset(spsc_rb_t *rb)
{
    rb->rd = rb->wr;
}

static size_t spsc_write(spsc_rb_t *rb, const uint8_t *data, size_t len)
{
    uint32_t avail = spsc_free(rb);
    if (len > avail) {
        len = avail;
    }
    if (len == 0) {
        return 0;
    }
    uint32_t pos = rb->wr & rb->mask;
    uint32_t first = (rb->mask + 1U) - pos;
    if (first >= len) {
        memcpy(rb->buf + pos, data, len);
    } else {
        memcpy(rb->buf + pos, data, first);
        memcpy(rb->buf, data + first, len - first);
    }
    __sync_synchronize();
    rb->wr += (uint32_t)len;
    return len;
}

static size_t spsc_read(spsc_rb_t *rb, uint8_t *out, size_t len)
{
    uint32_t avail = spsc_used(rb);
    if (len > avail) {
        len = avail;
    }
    if (len == 0) {
        return 0;
    }
    uint32_t pos = rb->rd & rb->mask;
    uint32_t first = (rb->mask + 1U) - pos;
    if (first >= len) {
        memcpy(out, rb->buf + pos, len);
    } else {
        memcpy(out, rb->buf + pos, first);
        memcpy(out + first, rb->buf, len - first);
    }
    __sync_synchronize();
    rb->rd += (uint32_t)len;
    return len;
}

typedef struct __attribute__((packed)) {
    uint8_t lx;
    uint8_t ly;
    uint8_t rx;
    uint8_t ry;
    uint8_t buttons0; // [3:0] D-pad hat (8=released), [4]Square, [5]Cross, [6]Circle, [7]Triangle
    uint8_t buttons1; // [0]L1, [1]R1, [2]L2, [3]R2, [4]Share, [5]Options, [6]L3, [7]R3
    uint8_t buttons2; // [0]PS, [1]Touchpad, [7:2]Counter
    uint8_t l2_trigger;
    uint8_t r2_trigger;
    uint8_t padding[54];
} ds4_input_report_t;

_Static_assert(sizeof(ds4_input_report_t) == 63, "DS4 report payload must be 63 bytes");

typedef struct __attribute__((packed)) {
    uint8_t msg_type;   // 0x00
    uint8_t length;     // 0x14 (20 bytes)
    uint8_t buttons0;   // Up(0) Down(1) Left(2) Right(3) Start(4) Back(5) L3(6) R3(7)
    uint8_t buttons1;   // LB(0) RB(1) Guide(2) [3] A(4) B(5) X(6) Y(7)
    uint8_t lt;
    uint8_t rt;
    int16_t lx;
    int16_t ly;
    int16_t rx;
    int16_t ry;
    uint8_t reserved[6];
} xinput_report_t;

_Static_assert(sizeof(xinput_report_t) == 20, "XInput report must be 20 bytes");

// StadiaWave Remote Mode Input Report payload (Report ID 0x10 prepended by tud_hid_report -> 64B total)
typedef struct __attribute__((packed)) {
    uint8_t proto_ver;     // 0x02 (backwards-compatible with 0x01 in bytes 0..18)
    uint8_t seq;           // 0..255
    uint8_t flags;         // active remote slot flags: bit0:ready, bit1:headset, bit2:mic_on, bit4:rumble_ready
    uint32_t buttons;      // Full 32-bit Stadia raw buttons (incl. Assistant bit10, Capture bit11, Stadia bit16)
    int16_t lx;
    int16_t ly;
    int16_t rx;
    int16_t ry;
    uint8_t l2;
    uint8_t r2;
    uint8_t battery_pct;   // 0..100, 0xFF if unknown (active remote slot)
    uint8_t gamepad_mode;  // Underlying fallback gamepad mode: 0=DS4, 1=XInput
    // SWAV v2 dual-controller telemetry (bytes 19..23)
    uint8_t dual_meta;     // bit0:p1_ready, bit1:p2_ready, bit2:usb_dual, bit3:swapped, bit4:active_remote_logical
    uint8_t p1_flags;      // logical P1 flags
    uint8_t p1_battery;    // logical P1 battery_pct
    uint8_t p2_flags;      // logical P2 flags
    uint8_t p2_battery;    // logical P2 battery_pct
    uint8_t reserved[39];
} swav_remote_report_t;

_Static_assert(sizeof(swav_remote_report_t) == 63, "Remote report payload must be 63 bytes");

#define SWAV_CMD_ENTER_REMOTE     0x01
#define SWAV_CMD_RETURN_GAMEPAD   0x02
#define SWAV_CMD_RUMBLE           0x03
#define SWAV_CMD_MIC_MODE         0x04
#define SWAV_CMD_BLE_PROV         0x05
#define SWAV_CMD_HID_KEYBOARD     0x06
#define SWAV_CMD_HID_MOUSE        0x07
#define SWAV_CMD_ENTER_BOOTLOADER 0x08
#define SWAV_CMD_RUMBLE_SLOT      0x09
#define SWAV_CMD_SWAP_SLOTS       0x0A
#define SWAV_CMD_SET_REMOTE_SLOT  0x0B
#define SWAV_CMD_SET_TANDEM       0x0C
#define SWAV_CMD_ATTEST_CHALLENGE 0x0D
#define SWAV_CMD_GET_PROFILE      0x0E
#define SWAV_CMD_SET_PROFILE      0x0F

#define SWAV_PROFILE_VERSION       1
#define SWAV_PROFILE_TARGET_DS4    0
#define SWAV_PROFILE_TARGET_XINPUT 1
#define SWAV_PROFILE_SLOT_SHARED   0xFF
#define SWAV_GP_BTN_COUNT          16
#define SWAV_GP_TURBO_ALLOW_MASK   0x3FFFU // Buttons 0..13 only (Options=14, Menu=15 excluded)

typedef struct __attribute__((packed)) {
    uint8_t  version;
    uint8_t  target_mode;     // 0=DS4, 1=XInput
    uint8_t  slot_scope;      // 0xFF=shared (future VIP: 0=P1, 1=P2)
    uint8_t  turbo_hz;        // 5..25 (default 10)
    uint16_t turbo_mask;      // bit 0..13: hold turbo
    uint16_t turbo_auto_mask; // bit 0..13: auto/toggle turbo
    uint8_t  remap[16];       // remap[phys_idx] = out_idx (0..15)
    uint8_t  flags;           // bit0: enabled (default 1)
    uint8_t  reserved[3];
} swav_gamepad_profile_t;

_Static_assert(sizeof(swav_gamepad_profile_t) == 28, "Gamepad profile must be 28 bytes");

#define REPORT_ID_REMOTE_KBD    0x02
#define REPORT_ID_REMOTE_MOUSE  0x03

typedef struct {
    uint8_t report_id;
    uint8_t len;
    uint8_t data[8];
} swav_hid_out_item_t;

#define SWAV_HID_OUT_Q_SIZE 32
static swav_hid_out_item_t s_hid_out_q[SWAV_HID_OUT_Q_SIZE];
static volatile uint8_t s_hid_out_head = 0;
static volatile uint8_t s_hid_out_tail = 0;

// NVS USB mode preference: 0=Auto (DS4 default, auto-switch to XInput on Windows 0xEE), 1=Force DS4, 2=Force XInput
#define USB_PREF_AUTO   0
#define USB_PREF_DS4    1
#define USB_PREF_XINPUT 2
// 3-second manual hardware combos (no Stadia key):
// - L1(8) + R1(9) + Options(5) [without Menu]    -> Switch driver (DS4 <-> Xbox 360)
// - L1(8) + R1(9) + Menu(4)    [without Options] -> Switch mode   (Gamepad <-> Remote)
#define COMBO_CHECK_MASK  ((1U << 8) | (1U << 9) | (1U << 5) | (1U << 4))
#define DRIVER_COMBO_MASK ((1U << 8) | (1U << 9) | (1U << 5))
#define MODE_COMBO_MASK   ((1U << 8) | (1U << 9) | (1U << 4))

typedef struct {
    stadia_controller_input_t raw_input;
    swav_remote_report_t remote;
    uint32_t raw_buttons;
    uint32_t prev_buttons;
    int64_t stadia_press_us;
    uint16_t prev_mapped_mask;
    uint16_t auto_turbo_latched;
    int64_t turbo_epoch_us;
    volatile uint8_t rumble_left;
    volatile uint8_t rumble_right;
    volatile bool rumble_dirty;
    volatile int64_t rumble_stop_us;
} usb_slot_state_t;

static portMUX_TYPE s_lock = portMUX_INITIALIZER_UNLOCKED;
static usb_slot_state_t s_slots[STADIA_MAX_SLOTS] = {
    {
        .remote = {.proto_ver = 0x02, .battery_pct = 0xFF},
    },
    {
        .remote = {.proto_ver = 0x02, .battery_pct = 0xFF},
    },
};
static volatile bool s_slots_swapped = false;
static volatile bool s_tandem_mode = false;
static volatile uint8_t s_active_remote_slot = 0; // physical slot index (0 or 1)
static usb_rumble_cb_t s_rumble_cb = NULL;

static inline uint8_t logical_to_phys(uint8_t logical)
{
    uint8_t l = (logical < STADIA_MAX_SLOTS) ? logical : 0;
    return s_slots_swapped ? (uint8_t)(l ^ 1U) : l;
}

static inline uint8_t phys_to_logical(uint8_t phys)
{
    uint8_t p = (phys < STADIA_MAX_SLOTS) ? phys : 0;
    return s_slots_swapped ? (uint8_t)(p ^ 1U) : p;
}

static volatile uint8_t s_usb_mode_pref = USB_PREF_AUTO;
static volatile usb_gamepad_mode_t s_last_gamepad_mode = USB_GAMEPAD_MODE_DS4;
static volatile bool s_mode_switch_pending = false;
static volatile usb_gamepad_mode_t s_mode_switch_target = USB_GAMEPAD_MODE_DS4;
static volatile bool s_mode_switch_dual = false;
static volatile bool s_mode_switch_save_nvs = false;
static volatile uint8_t s_mode_switch_rumble_pulses = 0;
static volatile uint8_t s_mode_switch_rumble_slot = 0;
static volatile bool s_ble_prov_pending = false;
static volatile int64_t s_bootloader_reboot_us = 0;
static hw_attest_resp_t s_attest_resp = {0};
static volatile bool s_attest_resp_pending = false;
static uint8_t s_winusb_attest_req[33] = {0};

static swav_gamepad_profile_t s_profiles[2];
static volatile uint8_t s_profile_save_mask = 0;
static uint8_t s_profile_resp[63] = {0};
static volatile bool s_profile_resp_pending = false;
static uint8_t s_winusb_profile_req[sizeof(swav_gamepad_profile_t)] = {0};

// XInput TinyUSB custom class driver state (up to 2 XInput interfaces: P1 + P2)
static uint8_t s_xinput_opened_count = 0;
static uint8_t s_xinput_ep_in[STADIA_MAX_SLOTS] = {0};
static uint8_t s_xinput_ep_out[STADIA_MAX_SLOTS] = {0};
CFG_TUSB_MEM_SECTION CFG_TUSB_MEM_ALIGN static uint8_t s_xinput_in_buf[STADIA_MAX_SLOTS][32];
CFG_TUSB_MEM_SECTION CFG_TUSB_MEM_ALIGN static uint8_t s_xinput_out_buf[STADIA_MAX_SLOTS][32];

static usb_phy_handle_t s_phy_hdl = NULL;
static spsc_rb_t s_spk_ring = {0};
static spsc_rb_t s_mic_ring = {0};
static volatile bool s_spk_active = false;
static volatile bool s_mic_active = false;
static volatile bool s_mic_primed = false;
static volatile bool s_spk_primed = false;
static volatile int s_mic_mute_frames = 0;

// UAC 2.0 Speaker Feature Unit state (-50 dB..0 dB)
static int8_t s_uac_mute[CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX + 1] = {0};
static int16_t s_uac_vol[CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX + 1] = {0};
static volatile bool s_spk_muted = false;
static volatile int32_t s_spk_gain_q15 = 32768; // 0 dB (1.0x) default

// UAC 2.0 Mic Feature Unit state (-12 dB..+24 dB, default +12 dB = 4.0x pickup boost)
static int8_t s_uac_mic_mute[2] = {0};
static int16_t s_uac_mic_vol[2] = {12 * 256, 12 * 256}; // +12 dB default
static volatile bool s_mic_muted = false;
static volatile int32_t s_mic_gain_q12 = 16384; // +12 dB (~4.0x in Q12) default

static volatile uint32_t s_spk_rb_drops = 0;
static volatile uint32_t s_uac_rx_gaps = 0;
static volatile uint32_t s_uac_max_gap_us = 0;
static volatile int64_t s_uac_last_rx_us = 0;

static volatile uint32_t s_hid_in_updates = 0;
static volatile uint32_t s_hid_done_cnt = 0;
static volatile uint32_t s_hid_get_rep_cnt = 0;
static volatile int64_t s_usb_mounted_us = 0;

void usb_bridge_notify_mic_start(void)
{
    s_mic_mute_frames = 3;
}

static uint8_t map_dpad_hat(uint32_t btn)
{
    bool up    = (btn & (1U << 0)) != 0;
    bool down  = (btn & (1U << 1)) != 0;
    bool left  = (btn & (1U << 2)) != 0;
    bool right = (btn & (1U << 3)) != 0;

    if (up && right)   return 1;
    if (down && right) return 3;
    if (down && left)  return 5;
    if (up && left)    return 7;
    if (up)            return 0;
    if (right)         return 2;
    if (down)          return 4;
    if (left)          return 6;
    return 8;
}

void usb_bridge_reset_slot(uint8_t slot)
{
    if (slot >= STADIA_MAX_SLOTS) return;
    portENTER_CRITICAL(&s_lock);
    memset(&s_slots[slot], 0, sizeof(s_slots[slot]));
    s_slots[slot].remote.proto_ver = 0x02;
    s_slots[slot].remote.battery_pct = 0xFF;
    portEXIT_CRITICAL(&s_lock);

    // If active remote slot disconnected while the other slot is ready, auto-fallback
    if (s_active_remote_slot == slot) {
        uint8_t other = (uint8_t)(slot ^ 1U);
        if (display_rpc_is_ready_slot(other)) {
            s_active_remote_slot = other;
        }
    }
}

static const uint8_t s_gp_btn_bit[SWAV_GP_BTN_COUNT] = {
    12,   // 0: A
    13,   // 1: B
    14,   // 2: X
    15,   // 3: Y
    8,    // 4: L1
    9,    // 5: R1
    0xFF, // 6: L2 (analog)
    0xFF, // 7: R2 (analog)
    6,    // 8: L3
    7,    // 9: R3
    0,    // 10: D-pad Up
    1,    // 11: D-pad Down
    2,    // 12: D-pad Left
    3,    // 13: D-pad Right
    5,    // 14: Options (...)
    4,    // 15: Menu (=)
};

#define SWAV_GP_REMAPPABLE_BTN_MASK \
    ((1U << 0) | (1U << 1) | (1U << 2) | (1U << 3) | \
     (1U << 4) | (1U << 5) | (1U << 6) | (1U << 7) | \
     (1U << 8) | (1U << 9) | (1U << 12) | (1U << 13) | (1U << 14) | (1U << 15))

static void gamepad_profile_init_default(swav_gamepad_profile_t *p, uint8_t target_mode)
{
    memset(p, 0, sizeof(*p));
    p->version = SWAV_PROFILE_VERSION;
    p->target_mode = (target_mode == SWAV_PROFILE_TARGET_XINPUT)
                         ? SWAV_PROFILE_TARGET_XINPUT
                         : SWAV_PROFILE_TARGET_DS4;
    p->slot_scope = SWAV_PROFILE_SLOT_SHARED;
    p->turbo_hz = 10;
    for (uint8_t i = 0; i < SWAV_GP_BTN_COUNT; i++) {
        p->remap[i] = i;
    }
    p->flags = 0x01;
}

static void gamepad_profile_sanitize(swav_gamepad_profile_t *p)
{
    p->version = SWAV_PROFILE_VERSION;
    p->target_mode = (p->target_mode == SWAV_PROFILE_TARGET_XINPUT)
                         ? SWAV_PROFILE_TARGET_XINPUT
                         : SWAV_PROFILE_TARGET_DS4;
    p->slot_scope = SWAV_PROFILE_SLOT_SHARED;
    if (p->turbo_hz < 5) p->turbo_hz = 5;
    if (p->turbo_hz > 25) p->turbo_hz = 25;
    p->turbo_auto_mask &= SWAV_GP_TURBO_ALLOW_MASK;
    p->turbo_mask = (uint16_t)((p->turbo_mask & SWAV_GP_TURBO_ALLOW_MASK) & ~p->turbo_auto_mask);
    for (uint8_t i = 0; i < SWAV_GP_BTN_COUNT; i++) {
        if (p->remap[i] >= SWAV_GP_BTN_COUNT) {
            p->remap[i] = i;
        }
    }
    p->flags &= 0x01;
    memset(p->reserved, 0, sizeof(p->reserved));
}

static void load_gamepad_profiles(void)
{
    gamepad_profile_init_default(&s_profiles[0], SWAV_PROFILE_TARGET_DS4);
    gamepad_profile_init_default(&s_profiles[1], SWAV_PROFILE_TARGET_XINPUT);

    nvs_handle_t nvs = 0;
    if (nvs_open("stadia_usb", NVS_READONLY, &nvs) != ESP_OK) {
        return;
    }
    const char *keys[2] = {"prof_ds4", "prof_xi"};
    for (uint8_t mode = 0; mode < 2; mode++) {
        size_t len = sizeof(swav_gamepad_profile_t);
        swav_gamepad_profile_t tmp;
        if (nvs_get_blob(nvs, keys[mode], &tmp, &len) == ESP_OK &&
            len == sizeof(swav_gamepad_profile_t) &&
            tmp.version == SWAV_PROFILE_VERSION) {
            tmp.target_mode = mode;
            gamepad_profile_sanitize(&tmp);
            s_profiles[mode] = tmp;
        }
    }
    nvs_close(nvs);
}

static void save_gamepad_profile(uint8_t target_mode)
{
    uint8_t idx = (target_mode == SWAV_PROFILE_TARGET_XINPUT) ? 1 : 0;
    swav_gamepad_profile_t copy;
    portENTER_CRITICAL(&s_lock);
    copy = s_profiles[idx];
    portEXIT_CRITICAL(&s_lock);

    const char *key = (idx == 1) ? "prof_xi" : "prof_ds4";
    nvs_handle_t nvs = 0;
    if (nvs_open("stadia_usb", NVS_READWRITE, &nvs) == ESP_OK) {
        nvs_set_blob(nvs, key, &copy, sizeof(copy));
        nvs_commit(nvs);
        nvs_close(nvs);
        ESP_LOGI(TAG, "Saved gamepad profile '%s' (hz=%u, turbo=0x%04x, auto=0x%04x)",
                 key, copy.turbo_hz, copy.turbo_mask, copy.turbo_auto_mask);
    }
}

static void build_profile_resp(uint8_t target_mode, uint8_t out[63])
{
    uint8_t idx = (target_mode == SWAV_PROFILE_TARGET_XINPUT) ? 1 : 0;
    swav_gamepad_profile_t copy;
    portENTER_CRITICAL(&s_lock);
    copy = s_profiles[idx];
    portEXIT_CRITICAL(&s_lock);

    memset(out, 0, 63);
    memcpy(out, "SWAV", 4);
    out[4] = SWAV_CMD_GET_PROFILE;
    out[5] = 0x00;
    memcpy(&out[6], &copy, sizeof(copy));
}

static void apply_gamepad_profile(const swav_gamepad_profile_t *incoming)
{
    if (!incoming || incoming->version != SWAV_PROFILE_VERSION || incoming->target_mode > 1) {
        return;
    }
    swav_gamepad_profile_t clean = *incoming;
    gamepad_profile_sanitize(&clean);
    uint8_t idx = clean.target_mode;

    portENTER_CRITICAL(&s_lock);
    s_profiles[idx] = clean;
    for (uint8_t s = 0; s < STADIA_MAX_SLOTS; s++) {
        s_slots[s].auto_turbo_latched = 0;
        s_slots[s].turbo_epoch_us = 0;
    }
    s_profile_save_mask |= (uint8_t)(1U << idx);
    portEXIT_CRITICAL(&s_lock);
}

static void apply_profile_to_input_locked(uint8_t slot,
                                          const stadia_controller_input_t *raw,
                                          const swav_gamepad_profile_t *prof,
                                          int64_t now_us,
                                          stadia_controller_input_t *out)
{
    *out = *raw;
    if (!prof || !(prof->flags & 0x01)) {
        return;
    }

    uint16_t mapped_mask = 0;
    uint8_t mapped_l2 = 0;
    uint8_t mapped_r2 = 0;

    for (uint8_t phys = 0; phys < SWAV_GP_BTN_COUNT; phys++) {
        uint8_t out_idx = prof->remap[phys];
        if (out_idx >= SWAV_GP_BTN_COUNT) {
            out_idx = phys;
        }
        bool pressed = false;
        uint8_t trig_val = 0;
        if (phys == 6) {
            trig_val = raw->l2;
            pressed = (trig_val > 20);
        } else if (phys == 7) {
            trig_val = raw->r2;
            pressed = (trig_val > 20);
        } else {
            uint8_t bit = s_gp_btn_bit[phys];
            pressed = ((raw->buttons & (1U << bit)) != 0);
            trig_val = pressed ? 255 : 0;
        }

        if (out_idx == 6) {
            if (trig_val > mapped_l2) mapped_l2 = trig_val;
        } else if (out_idx == 7) {
            if (trig_val > mapped_r2) mapped_r2 = trig_val;
        }

        if (pressed) {
            mapped_mask |= (uint16_t)(1U << out_idx);
        }
    }

    usb_slot_state_t *st = &s_slots[slot];
    uint16_t rising = (uint16_t)(mapped_mask & ~st->prev_mapped_mask);
    st->prev_mapped_mask = mapped_mask;

    uint16_t auto_mask = (uint16_t)(prof->turbo_auto_mask & SWAV_GP_TURBO_ALLOW_MASK);
    st->auto_turbo_latched = (uint16_t)((st->auto_turbo_latched ^ (rising & auto_mask)) & auto_mask);

    uint16_t hold_mask = (uint16_t)((prof->turbo_mask & ~auto_mask) & SWAV_GP_TURBO_ALLOW_MASK);
    uint16_t active_turbo = (uint16_t)((mapped_mask & hold_mask) | st->auto_turbo_latched);

    uint16_t out_mask = mapped_mask;
    if (active_turbo != 0) {
        if (st->turbo_epoch_us == 0) {
            st->turbo_epoch_us = now_us;
        }
        uint8_t hz = (prof->turbo_hz >= 5 && prof->turbo_hz <= 25) ? prof->turbo_hz : 10;
        int64_t period_us = 1000000LL / (int64_t)hz;
        int64_t phase_us = (now_us - st->turbo_epoch_us) % period_us;
        bool pulse_on = phase_us < (period_us / 2);
        out_mask = (uint16_t)((mapped_mask & ~active_turbo) | (pulse_on ? active_turbo : 0));
        if (active_turbo & (1U << 6)) {
            mapped_l2 = pulse_on ? (mapped_l2 > 20 ? mapped_l2 : 255) : 0;
        }
        if (active_turbo & (1U << 7)) {
            mapped_r2 = pulse_on ? (mapped_r2 > 20 ? mapped_r2 : 255) : 0;
        }
    } else {
        st->turbo_epoch_us = 0;
    }

    uint32_t out_buttons = raw->buttons & ~SWAV_GP_REMAPPABLE_BTN_MASK;
    for (uint8_t idx = 0; idx < SWAV_GP_BTN_COUNT; idx++) {
        uint8_t bit = s_gp_btn_bit[idx];
        if (bit < 32 && (out_mask & (1U << idx))) {
            out_buttons |= (1U << bit);
        }
    }
    out->buttons = out_buttons;
    out->l2 = mapped_l2;
    out->r2 = mapped_r2;
}

static inline int16_t clamp_i16_sum(int32_t a, int32_t b)
{
    int32_t s = a + b;
    if (s > 32767) return 32767;
    if (s < -32768) return -32768;
    return (int16_t)s;
}

static void build_ds4_and_xinput(const stadia_controller_input_t *in,
                                 ds4_input_report_t *out_ds4,
                                 xinput_report_t *out_xinput)
{
    ds4_input_report_t next = {0};
    next.lx = (uint8_t)(((int32_t)in->lx + 32768) >> 8);
    next.ly = (uint8_t)(255 - (((int32_t)in->ly + 32768) >> 8));
    next.rx = (uint8_t)(((int32_t)in->rx + 32768) >> 8);
    next.ry = (uint8_t)(255 - (((int32_t)in->ry + 32768) >> 8));

    uint32_t b = in->buttons;
    uint8_t b0 = map_dpad_hat(b);
    if (b & (1U << 14)) b0 |= (1U << 4); // X -> Square
    if (b & (1U << 12)) b0 |= (1U << 5); // A -> Cross
    if (b & (1U << 13)) b0 |= (1U << 6); // B -> Circle
    if (b & (1U << 15)) b0 |= (1U << 7); // Y -> Triangle
    next.buttons0 = b0;

    uint8_t b1 = 0;
    if (b & (1U << 8))    b1 |= (1U << 0); // L1
    if (b & (1U << 9))    b1 |= (1U << 1); // R1
    if (in->l2 > 20)      b1 |= (1U << 2); // L2 digital
    if (in->r2 > 20)      b1 |= (1U << 3); // R2 digital
    if (b & (1U << 5))    b1 |= (1U << 4); // Options (...) -> Share
    if (b & (1U << 4))    b1 |= (1U << 5); // Menu (=) -> Options
    if (b & (1U << 6))    b1 |= (1U << 6); // L3
    if (b & (1U << 7))    b1 |= (1U << 7); // R3
    next.buttons1 = b1;

    uint8_t b2 = 0;
    if (b & (1U << 16))   b2 |= (1U << 0); // Stadia -> PS
    if (b & (1U << 11))   b2 |= (1U << 1); // Capture -> Touchpad click
    next.buttons2 = b2;

    next.l2_trigger = in->l2;
    next.r2_trigger = in->r2;

    xinput_report_t xnext = {.msg_type = 0x00, .length = 0x14};
    uint8_t xb0 = 0;
    if (b & (1U << 0))  xb0 |= (1U << 0); // D-pad Up
    if (b & (1U << 1))  xb0 |= (1U << 1); // D-pad Down
    if (b & (1U << 2))  xb0 |= (1U << 2); // D-pad Left
    if (b & (1U << 3))  xb0 |= (1U << 3); // D-pad Right
    if (b & (1U << 4))  xb0 |= (1U << 4); // Menu (=) -> Start
    if (b & (1U << 5))  xb0 |= (1U << 5); // Options (...) -> Back
    if (b & (1U << 6))  xb0 |= (1U << 6); // L3
    if (b & (1U << 7))  xb0 |= (1U << 7); // R3
    xnext.buttons0 = xb0;

    uint8_t xb1 = 0;
    if (b & (1U << 8))  xb1 |= (1U << 0); // L1 -> LB
    if (b & (1U << 9))  xb1 |= (1U << 1); // R1 -> RB
    if (b & (1U << 16)) xb1 |= (1U << 2); // Stadia -> Guide
    if (b & (1U << 12)) xb1 |= (1U << 4); // A
    if (b & (1U << 13)) xb1 |= (1U << 5); // B
    if (b & (1U << 14)) xb1 |= (1U << 6); // X
    if (b & (1U << 15)) xb1 |= (1U << 7); // Y
    xnext.buttons1 = xb1;
    xnext.lt = in->l2;
    xnext.rt = in->r2;
    xnext.lx = in->lx;
    xnext.ly = in->ly;
    xnext.rx = in->rx;
    xnext.ry = in->ry;

    if (out_ds4) *out_ds4 = next;
    if (out_xinput) *out_xinput = xnext;
}

void usb_bridge_update_input(uint8_t slot, const stadia_controller_input_t *in)
{
    if (slot >= STADIA_MAX_SLOTS || !in) return;
    s_hid_in_updates++;

    uint32_t b = in->buttons;

    // Build StadiaWave Remote 63B payload
    swav_remote_report_t rnext = {0};
    rnext.proto_ver = 0x02;
    rnext.buttons = b;
    rnext.lx = in->lx;
    rnext.ly = in->ly;
    rnext.rx = in->rx;
    rnext.ry = in->ry;
    rnext.l2 = in->l2;
    rnext.r2 = in->r2;
    rnext.flags = (in->headset_plugged ? (1U << 1) : 0);
    if (in->battery_level > 0.0f) {
        int pct = (int)(in->battery_level * 100.0f + 0.5f);
        if (pct > 100) pct = 100;
        rnext.battery_pct = (uint8_t)pct;
    } else {
        rnext.battery_pct = 0xFF;
    }

    // In Remote mode, a SHORT press-and-release (< 800ms) of Stadia on the inactive controller
    // claims Remote focus. Using release < 800ms ensures holding Stadia for 4s to power off
    // the inactive controller NEVER steals focus away from the active controller.
    bool stadia_now = (b & (1U << 16)) != 0;
    bool stadia_prev = (s_slots[slot].prev_buttons & (1U << 16)) != 0;
    s_slots[slot].prev_buttons = b;
    if (stadia_now && !stadia_prev) {
        s_slots[slot].stadia_press_us = esp_timer_get_time();
    } else if (!stadia_now && stadia_prev && s_slots[slot].stadia_press_us > 0) {
        int64_t held_us = esp_timer_get_time() - s_slots[slot].stadia_press_us;
        s_slots[slot].stadia_press_us = 0;
        if (usb_descriptors_get_mode() == USB_GAMEPAD_MODE_REMOTE &&
            held_us < 800000 && s_active_remote_slot != slot) {
            s_active_remote_slot = slot;
            game_session_trigger_pulse(slot, 1);
            ESP_LOGI(TAG, "Remote focus transferred to physical slot %u (logical P%u)",
                     slot, (unsigned)(phys_to_logical(slot) + 1));
        }
    }

    portENTER_CRITICAL(&s_lock);
    s_slots[slot].raw_input = *in;
    s_slots[slot].remote = rnext;
    s_slots[slot].raw_buttons = b;
    portEXIT_CRITICAL(&s_lock);
}

void usb_bridge_notify_windows_host(void)
{
    if (s_usb_mode_pref == USB_PREF_AUTO &&
        usb_descriptors_get_mode() == USB_GAMEPAD_MODE_DS4 &&
        !s_mode_switch_pending) {
        s_mode_switch_target = USB_GAMEPAD_MODE_XINPUT;
        s_mode_switch_dual = usb_descriptors_is_dual();
        s_mode_switch_save_nvs = false;
        s_mode_switch_rumble_pulses = 0;
        s_mode_switch_pending = true;
    }
}

//--------------------------------------------------------------------+
// TinyUSB Custom Xbox 360 XInput Class Driver (Single & Dual P1/P2)
//--------------------------------------------------------------------+
static void xinput_drv_init(void)
{
    s_xinput_opened_count = 0;
    memset(s_xinput_ep_in, 0, sizeof(s_xinput_ep_in));
    memset(s_xinput_ep_out, 0, sizeof(s_xinput_ep_out));
}

static void xinput_drv_reset(uint8_t rhport)
{
    (void)rhport;
    s_xinput_opened_count = 0;
    memset(s_xinput_ep_in, 0, sizeof(s_xinput_ep_in));
    memset(s_xinput_ep_out, 0, sizeof(s_xinput_ep_out));
}

static uint16_t xinput_drv_open(uint8_t rhport, tusb_desc_interface_t const *desc_intf, uint16_t max_len)
{
    // Also claim 0-endpoint WinUSB Control interface (FF/57/01) in XInput mode
    if (desc_intf->bInterfaceClass == 0xFF &&
        desc_intf->bInterfaceSubClass == 0x57 &&
        desc_intf->bInterfaceProtocol == 0x01) {
        return sizeof(tusb_desc_interface_t);
    }

    if (desc_intf->bInterfaceClass != 0xFF ||
        desc_intf->bInterfaceSubClass != 0x5D ||
        desc_intf->bInterfaceProtocol != 0x01) {
        return 0;
    }
    if (s_xinput_opened_count >= STADIA_MAX_SLOTS) {
        return 0;
    }
    uint8_t idx = s_xinput_opened_count++;
    uint8_t const *p_desc = (uint8_t const *)desc_intf;
    uint8_t const *desc_end = p_desc + max_len;
    uint16_t drv_len = sizeof(tusb_desc_interface_t);
    p_desc = tu_desc_next(p_desc);

    while (p_desc < desc_end &&
           tu_desc_type(p_desc) != TUSB_DESC_INTERFACE &&
           tu_desc_type(p_desc) != TUSB_DESC_INTERFACE_ASSOCIATION) {
        if (tu_desc_type(p_desc) == TUSB_DESC_ENDPOINT) {
            tusb_desc_endpoint_t const *desc_ep = (tusb_desc_endpoint_t const *)p_desc;
            if (!usbd_edpt_open(rhport, desc_ep)) {
                return 0;
            }
            if (tu_edpt_dir(desc_ep->bEndpointAddress) == TUSB_DIR_IN) {
                s_xinput_ep_in[idx] = desc_ep->bEndpointAddress;
            } else {
                s_xinput_ep_out[idx] = desc_ep->bEndpointAddress;
            }
        }
        drv_len += tu_desc_len(p_desc);
        p_desc = tu_desc_next(p_desc);
    }

    if (s_xinput_ep_out[idx]) {
        usbd_edpt_xfer(rhport, s_xinput_ep_out[idx], s_xinput_out_buf[idx], sizeof(s_xinput_out_buf[idx]));
    }
    return drv_len;
}

static bool xinput_drv_control_xfer_cb(uint8_t rhport, uint8_t stage, tusb_control_request_t const *request)
{
    (void)rhport;
    (void)stage;
    (void)request;
    return false;
}

static bool xinput_drv_xfer_cb(uint8_t rhport, uint8_t ep_addr, xfer_result_t result, uint32_t xferred_bytes)
{
    for (uint8_t idx = 0; idx < STADIA_MAX_SLOTS; idx++) {
        if (ep_addr == s_xinput_ep_out[idx] && s_xinput_ep_out[idx] != 0) {
            if (result == XFER_RESULT_SUCCESS && xferred_bytes >= 5 &&
                s_xinput_out_buf[idx][0] == 0x00 && s_xinput_out_buf[idx][1] == 0x08) {
                uint8_t left = s_xinput_out_buf[idx][3];
                uint8_t right = s_xinput_out_buf[idx][4];
                if (s_tandem_mode && idx == 0) {
                    for (uint8_t p = 0; p < STADIA_MAX_SLOTS; p++) {
                        s_slots[p].rumble_left = left;
                        s_slots[p].rumble_right = right;
                        s_slots[p].rumble_stop_us = 0;
                        s_slots[p].rumble_dirty = true;
                    }
                } else {
                    uint8_t phys = logical_to_phys(idx);
                    s_slots[phys].rumble_left = left;
                    s_slots[phys].rumble_right = right;
                    s_slots[phys].rumble_stop_us = 0;
                    s_slots[phys].rumble_dirty = true;
                }
            }
            usbd_edpt_xfer(rhport, s_xinput_ep_out[idx], s_xinput_out_buf[idx], sizeof(s_xinput_out_buf[idx]));
            return true;
        }
        if (ep_addr == s_xinput_ep_in[idx] && s_xinput_ep_in[idx] != 0) {
            s_hid_done_cnt++;
            return true;
        }
    }
    return true;
}

static usbd_class_driver_t const s_xinput_driver = {
    .name            = "XINPUT",
    .init            = xinput_drv_init,
    .deinit          = NULL,
    .reset           = xinput_drv_reset,
    .open            = xinput_drv_open,
    .control_xfer_cb = xinput_drv_control_xfer_cb,
    .xfer_cb         = xinput_drv_xfer_cb,
    .xfer_isr        = NULL,
    .sof             = NULL,
};

usbd_class_driver_t const *usbd_app_driver_get_cb(uint8_t *driver_count)
{
    *driver_count = 1;
    return &s_xinput_driver;
}

// Microsoft OS 1.0 Extended Compat ID Descriptor (Single XInput, 64B):
//   Section 0: Interface 0 (MI_00) -> XUSB10 (Windows xusb22.sys)
//   Section 1: Interface 5 (MI_05) -> WINUSB (0-EP Companion wake control)
static uint8_t const s_ms_os_compat_id_xusb10[64] = {
    0x40, 0x00, 0x00, 0x00, // dwLength = 64
    0x00, 0x01,             // bcdVersion = 1.00
    0x04, 0x00,             // wIndex = 0x0004 (Extended Compat ID)
    0x02,                   // bCount = 2 function sections
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    // Section 0: Interface 0 -> XUSB10
    0x00, 0x01,
    'X', 'U', 'S', 'B', '1', '0', 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    // Section 1: Interface 5 -> WINUSB
    ITF_NUM_XINPUT_WINUSB, 0x01,
    'W', 'I', 'N', 'U', 'S', 'B', 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00
};

// Microsoft OS 1.0 Extended Compat ID Descriptor (Dual XInput, 88B):
//   Section 0: Interface 0 (MI_00) -> XUSB10 (P1)
//   Section 1: Interface 5 (MI_05) -> XUSB10 (P2)
//   Section 2: Interface 6 (MI_06) -> WINUSB (0-EP Companion control)
static uint8_t const s_ms_os_compat_id_xusb10_dual[88] = {
    0x58, 0x00, 0x00, 0x00, // dwLength = 88
    0x00, 0x01,             // bcdVersion = 1.00
    0x04, 0x00,             // wIndex = 0x0004 (Extended Compat ID)
    0x03,                   // bCount = 3 function sections
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    // Section 0: Interface 0 -> XUSB10 (P1)
    0x00, 0x01,
    'X', 'U', 'S', 'B', '1', '0', 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    // Section 1: Interface 5 -> XUSB10 (P2)
    ITF_NUM_XINPUT_P2, 0x01,
    'X', 'U', 'S', 'B', '1', '0', 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    // Section 2: Interface 6 -> WINUSB (Control)
    ITF_NUM_XINPUT_DUAL_WINUSB, 0x01,
    'W', 'I', 'N', 'U', 'S', 'B', 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00
};

// Microsoft OS 1.0 Extended Properties Descriptor (146B) for Interface 5 (MI_05):
// Registers DeviceInterfaceGUIDs (REG_MULTI_SZ) so Windows user-mode WinUSB / nusb
// can open MI_05 without Zadig or manual registry edits.
static uint8_t const s_ms_os_ext_prop_winusb[146] = {
    // Header (10 bytes)
    0x92, 0x00, 0x00, 0x00, // dwLength = 146
    0x00, 0x01,             // bcdVersion = 1.00
    0x05, 0x00,             // wIndex = 0x0005 (Extended Properties)
    0x01, 0x00,             // wCount = 1 custom property section
    // Custom Property Section 0 (136 bytes)
    0x88, 0x00, 0x00, 0x00, // dwSize = 136
    0x07, 0x00, 0x00, 0x00, // dwPropertyDataType = 7 (REG_MULTI_SZ)
    0x2A, 0x00,             // wPropertyNameLength = 42 bytes ("DeviceInterfaceGUIDs\0" UTF-16LE)
    'D', 0x00, 'e', 0x00, 'v', 0x00, 'i', 0x00, 'c', 0x00, 'e', 0x00,
    'I', 0x00, 'n', 0x00, 't', 0x00, 'e', 0x00, 'r', 0x00, 'f', 0x00,
    'a', 0x00, 'c', 0x00, 'e', 0x00, 'G', 0x00, 'U', 0x00, 'I', 0x00,
    'D', 0x00, 's', 0x00, 0x00, 0x00,
    0x50, 0x00, 0x00, 0x00, // dwPropertyDataLength = 80 bytes (GUID + double NUL UTF-16LE)
    '{', 0x00, '9', 0x00, 'C', 0x00, '6', 0x00, 'A', 0x00, '4', 0x00,
    'E', 0x00, '2', 0x00, '1', 0x00, '-', 0x00, '7', 0x00, 'D', 0x00,
    '3', 0x00, 'B', 0x00, '-', 0x00, '4', 0x00, 'B', 0x00, '9', 0x00,
    'E', 0x00, '-', 0x00, '8', 0x00, 'F', 0x00, '1', 0x00, 'A', 0x00,
    '-', 0x00, '5', 0x00, '7', 0x00, 'A', 0x00, '1', 0x00, '0', 0x00,
    '0', 0x00, '0', 0x00, '0', 0x00, '0', 0x00, '0', 0x00, '0', 0x00,
    '5', 0x00, '}', 0x00, 0x00, 0x00, 0x00, 0x00
};

_Static_assert(sizeof(s_ms_os_ext_prop_winusb) == 146, "MS OS 1.0 Ext Prop size mismatch");

static uint8_t build_live_slot_flags(uint8_t phys, uint8_t base_flags)
{
    uint8_t flags = base_flags & (1U << 1); // preserve headset_plugged
    if (display_rpc_is_ready_slot(phys)) flags |= (1U << 0);
    if (phys == 0 && display_rpc_is_mic_active()) flags |= (1U << 2);
    if (game_session_is_connected_slot(phys)) flags |= (1U << 4);
    return flags;
}

static uint8_t build_dual_meta(void)
{
    uint8_t p1_phys = logical_to_phys(0);
    uint8_t p2_phys = logical_to_phys(1);
    uint8_t meta = 0;
    if (display_rpc_is_ready_slot(p1_phys)) meta |= (1U << 0);
    if (display_rpc_is_ready_slot(p2_phys)) meta |= (1U << 1);
    if (usb_descriptors_is_dual()) meta |= (1U << 2);
    if (s_slots_swapped) meta |= (1U << 3);
    if (phys_to_logical(s_active_remote_slot) == 1) meta |= (1U << 4);
    if (s_tandem_mode) meta |= (1U << 5);
    return meta;
}

static void set_tandem_mode(bool enabled)
{
    if (s_tandem_mode == enabled) return;
    s_tandem_mode = enabled;
    ESP_LOGI(TAG, "Wireless Tandem mode -> %s", enabled ? "ON (2-in-1 Co-Pilot)" : "OFF (Independent 2P)");
    for (uint8_t p = 0; p < STADIA_MAX_SLOTS; p++) {
        if (game_session_is_connected_slot(p)) {
            game_session_trigger_pulse(p, 1);
        }
    }
    usb_gamepad_mode_t cur = usb_descriptors_get_mode();
    if (cur != USB_GAMEPAD_MODE_REMOTE && !s_mode_switch_pending) {
        bool want_dual = (!enabled) && display_rpc_is_ready_slot(1);
        if (usb_descriptors_is_dual() != want_dual) {
            s_mode_switch_target = cur;
            s_mode_switch_dual = want_dual;
            s_mode_switch_save_nvs = false;
            s_mode_switch_rumble_pulses = 0;
            s_mode_switch_pending = true;
        }
    }
}

static void swap_player_slots(void)
{
    s_slots_swapped = !s_slots_swapped;
    uint8_t new_p1 = logical_to_phys(0);
    uint8_t new_p2 = logical_to_phys(1);
    if (game_session_is_connected_slot(new_p1)) {
        game_session_trigger_pulse(new_p1, 1);
    }
    if (game_session_is_connected_slot(new_p2)) {
        game_session_trigger_pulse(new_p2, 2);
    }
    ESP_LOGI(TAG, "Player slots swapped: P1=phys%u, P2=phys%u", new_p1, new_p2);
}

static void trigger_remote_switch(bool enter_remote)
{
    if (s_mode_switch_pending) return;
    usb_gamepad_mode_t cur = usb_descriptors_get_mode();
    if (enter_remote && cur != USB_GAMEPAD_MODE_REMOTE) {
        s_last_gamepad_mode = cur;
        s_mode_switch_target = USB_GAMEPAD_MODE_REMOTE;
        s_mode_switch_dual = false;
        s_mode_switch_save_nvs = false; // Never persist Remote mode to NVS
        s_mode_switch_rumble_pulses = 0;
        s_mode_switch_pending = true;
    } else if (!enter_remote && cur == USB_GAMEPAD_MODE_REMOTE) {
        s_mode_switch_target = s_last_gamepad_mode;
        s_mode_switch_dual = (!s_tandem_mode) && display_rpc_is_ready_slot(0) && display_rpc_is_ready_slot(1);
        s_mode_switch_save_nvs = false;
        s_mode_switch_rumble_pulses = 0;
        s_mode_switch_pending = true;
    }
}

static void build_swav_status_payload(uint8_t *buf, size_t len)
{
    if (!buf || len < 9) {
        return;
    }
    memset(buf, 0, len);
    memcpy(buf, "SWAV", 4);
    buf[4] = 0x02; // proto_ver = 2 (backwards-compatible with v1 bytes 0..40)
    buf[5] = (uint8_t)usb_descriptors_get_mode();
    buf[6] = (uint8_t)s_last_gamepad_mode;

    uint8_t p1_phys = logical_to_phys(0);
    uint8_t p2_phys = logical_to_phys(1);
    uint8_t p1_base = 0, p2_base = 0;
    uint8_t p1_batt = 0xFF, p2_batt = 0xFF;
    portENTER_CRITICAL(&s_lock);
    p1_base = s_slots[p1_phys].remote.flags;
    p1_batt = s_slots[p1_phys].remote.battery_pct;
    p2_base = s_slots[p2_phys].remote.flags;
    p2_batt = s_slots[p2_phys].remote.battery_pct;
    portEXIT_CRITICAL(&s_lock);

    buf[7] = build_live_slot_flags(p1_phys, p1_base);
    buf[8] = p1_batt;
    if (len >= 41) {
        const esp_app_desc_t *app_desc = esp_app_get_description();
        if (app_desc && app_desc->version[0] != '\0') {
            size_t vlen = strnlen(app_desc->version, 31);
            memcpy(&buf[9], app_desc->version, vlen);
            buf[9 + vlen] = '\0';
        }
    }
    if (len >= 44) {
        buf[41] = build_dual_meta();
        buf[42] = build_live_slot_flags(p2_phys, p2_base);
        buf[43] = p2_batt;
    }
}

bool tud_vendor_control_xfer_cb(uint8_t rhport, uint8_t stage, tusb_control_request_t const *request)
{
    if (stage == CONTROL_STAGE_DATA) {
        if (usb_descriptors_get_mode() == USB_GAMEPAD_MODE_XINPUT &&
            request->bmRequestType_bit.type == TUSB_REQ_TYPE_VENDOR &&
            request->bRequest == 0x57) {
            if (request->wValue == 0x000C &&
                request->wLength == sizeof(s_winusb_attest_req)) {
                hw_attest_compute(s_winusb_attest_req[0], &s_winusb_attest_req[1], &s_attest_resp);
                s_attest_resp_pending = true;
            } else if (request->wValue == 0x0010 &&
                       request->wLength == sizeof(s_winusb_profile_req)) {
                swav_gamepad_profile_t prof;
                memcpy(&prof, s_winusb_profile_req, sizeof(prof));
                apply_gamepad_profile(&prof);
            }
        }
        return true;
    }
    if (stage != CONTROL_STAGE_SETUP) {
        return true;
    }
    if (usb_descriptors_get_mode() == USB_GAMEPAD_MODE_XINPUT &&
        request->bmRequestType_bit.type == TUSB_REQ_TYPE_VENDOR) {
        bool is_dual = usb_descriptors_is_dual();
        uint8_t winusb_itf = is_dual ? ITF_NUM_XINPUT_DUAL_WINUSB : ITF_NUM_XINPUT_WINUSB;

        if (request->bRequest == 0x01 && request->wIndex == 0x0004) {
            if (is_dual) {
                return tud_control_xfer(rhport, request, (void *)(uintptr_t)s_ms_os_compat_id_xusb10_dual,
                                        sizeof(s_ms_os_compat_id_xusb10_dual));
            }
            return tud_control_xfer(rhport, request, (void *)(uintptr_t)s_ms_os_compat_id_xusb10,
                                    sizeof(s_ms_os_compat_id_xusb10));
        }
        if (request->bRequest == 0x01 && request->wIndex == 0x0005 &&
            (request->wValue & 0xFF) == winusb_itf) {
            return tud_control_xfer(rhport, request, (void *)(uintptr_t)s_ms_os_ext_prop_winusb,
                                    sizeof(s_ms_os_ext_prop_winusb));
        }
        // Windows Companion commands on WinUSB Control Interface: bRequest=0x57
        if (request->bRequest == 0x57) {
            switch (request->wValue) {
                case 0x0001: // Enter Remote
                    trigger_remote_switch(true);
                    return tud_control_status(rhport, request);
                case 0x0002: { // 1Hz SWAV v2 status telemetry
                    static uint8_t status_buf[63];
                    build_swav_status_payload(status_buf, sizeof(status_buf));
                    return tud_control_xfer(rhport, request, status_buf, sizeof(status_buf));
                }
                case 0x0003: // Trigger BLE provisioning scan
                    s_ble_prov_pending = true;
                    return tud_control_status(rhport, request);
                case 0x0004: // Reboot into USB ROM download mode
                    s_bootloader_reboot_us = esp_timer_get_time() + 50000;
                    return tud_control_status(rhport, request);
                case 0x0005: // Swap P1 / P2
                    swap_player_slots();
                    return tud_control_status(rhport, request);
                case 0x0006: // Pulse logical P1 (1x)
                    game_session_trigger_pulse(logical_to_phys(0), 1);
                    return tud_control_status(rhport, request);
                case 0x0007: // Pulse logical P2 (2x)
                    game_session_trigger_pulse(logical_to_phys(1), 2);
                    return tud_control_status(rhport, request);
                case 0x0008: // Set active Remote slot to logical P1
                    s_active_remote_slot = logical_to_phys(0);
                    game_session_trigger_pulse(s_active_remote_slot, 1);
                    return tud_control_status(rhport, request);
                case 0x0009: // Set active Remote slot to logical P2
                    s_active_remote_slot = logical_to_phys(1);
                    game_session_trigger_pulse(s_active_remote_slot, 1);
                    return tud_control_status(rhport, request);
                case 0x000A: // Disable Wireless Tandem mode
                    set_tandem_mode(false);
                    return tud_control_status(rhport, request);
                case 0x000B: // Enable Wireless Tandem mode
                    set_tandem_mode(true);
                    return tud_control_status(rhport, request);
                case 0x000C: // Hardware attestation challenge (OUT: slot[1] + nonce[32])
                    if (request->bmRequestType_bit.direction == TUSB_DIR_OUT &&
                        request->wLength == sizeof(s_winusb_attest_req)) {
                        return tud_control_xfer(rhport, request, s_winusb_attest_req,
                                                sizeof(s_winusb_attest_req));
                    }
                    break;
                case 0x000D: // Hardware attestation response (IN: 63B hw_attest_resp_t)
                    if (request->bmRequestType_bit.direction == TUSB_DIR_IN &&
                        s_attest_resp_pending) {
                        s_attest_resp_pending = false;
                        return tud_control_xfer(rhport, request, &s_attest_resp,
                                                sizeof(s_attest_resp));
                    }
                    break;
                case 0x000E: // Get DS4 profile (IN: 63B)
                case 0x000F: // Get XInput profile (IN: 63B)
                    if (request->bmRequestType_bit.direction == TUSB_DIR_IN) {
                        static uint8_t s_winusb_prof_in[63];
                        build_profile_resp((request->wValue == 0x000F) ? 1 : 0, s_winusb_prof_in);
                        return tud_control_xfer(rhport, request, s_winusb_prof_in,
                                                sizeof(s_winusb_prof_in));
                    }
                    break;
                case 0x0010: // Set profile (OUT: 28B swav_gamepad_profile_t)
                    if (request->bmRequestType_bit.direction == TUSB_DIR_OUT &&
                        request->wLength == sizeof(s_winusb_profile_req)) {
                        return tud_control_xfer(rhport, request, s_winusb_profile_req,
                                                sizeof(s_winusb_profile_req));
                    }
                    break;
                default:
                    break;
            }
        }
    }
    return false;
}

static bool xinput_send_report(uint8_t logical_idx, const xinput_report_t *rep)
{
    if (logical_idx >= STADIA_MAX_SLOTS) return false;
    uint8_t ep = s_xinput_ep_in[logical_idx];
    if (!ep || usbd_edpt_busy(0, ep)) {
        return false;
    }
    memcpy(s_xinput_in_buf[logical_idx], rep, sizeof(xinput_report_t));
    return usbd_edpt_xfer(0, ep, s_xinput_in_buf[logical_idx], sizeof(xinput_report_t));
}

void usb_bridge_set_rumble_cb(usb_rumble_cb_t cb)
{
    s_rumble_cb = cb;
}

//--------------------------------------------------------------------+
// TinyUSB Device & HID Callbacks
//--------------------------------------------------------------------+
void tud_mount_cb(void)
{
    s_usb_mounted_us = esp_timer_get_time();
    s_spk_active = false;
    s_mic_active = false;
    usb_gamepad_mode_t m = usb_descriptors_get_mode();
    const char *mname = (m == USB_GAMEPAD_MODE_XINPUT) ? "Xbox 360 XInput" :
                        (m == USB_GAMEPAD_MODE_REMOTE) ? "StadiaWave Remote" : "DS4 HID";
    ESP_LOGI(TAG, "USB Mounted on host (%s + UAC 2.0)", mname);
}

void tud_umount_cb(void)
{
    s_usb_mounted_us = 0;
    s_spk_active = false;
    s_mic_active = false;
    ESP_LOGI(TAG, "USB Unmounted");
}

void tud_suspend_cb(bool remote_wakeup_en)
{
    (void)remote_wakeup_en;
    s_spk_active = false;
    s_mic_active = false;
}

void tud_resume_cb(void)
{
}

void tud_hid_report_complete_cb(uint8_t instance, uint8_t const *report, uint16_t len)
{
    (void)instance;
    (void)report;
    (void)len;
    s_hid_done_cnt++;
}

uint16_t tud_hid_get_report_cb(uint8_t instance, uint8_t report_id, hid_report_type_t report_type,
                               uint8_t *buffer, uint16_t reqlen)
{
    (void)instance;
    s_hid_get_rep_cnt++;
    if (report_type != HID_REPORT_TYPE_FEATURE) return 0;

    if (report_id == 0x02 && reqlen >= 36) {
        memset(buffer, 0, 36);
        return 36;
    }
    if (report_id == 0x12 && reqlen >= 15) {
        static const uint8_t mac_info[15] = {
            0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x01, 0x08, 0x25, 0x00,
            0x11, 0x22, 0x33, 0x44, 0x55, 0x66
        };
        memcpy(buffer, mac_info, 15);
        buffer[5] = (uint8_t)(0x01 + instance); // Distinct DS4 MAC per HID instance (P1=..:01, P2=..:02)
        return 15;
    }
    if (report_id == 0xA3 && reqlen >= 48) {
        memset(buffer, 0, 48);
        memcpy(buffer, "Nov 28 2026", 11);
        memcpy(buffer + 16, "21:30:00", 8);
        return 48;
    }
    if (report_id == 0xF0 && reqlen >= 63) {
        if (s_attest_resp_pending) {
            memcpy(buffer, &s_attest_resp, sizeof(s_attest_resp));
            s_attest_resp_pending = false;
            return 63;
        }
        if (s_profile_resp_pending) {
            memcpy(buffer, s_profile_resp, sizeof(s_profile_resp));
            s_profile_resp_pending = false;
            return 63;
        }
        build_swav_status_payload(buffer, 63);
        return 63;
    }
    return 0;
}

static inline int8_t clamp_i8_sum(int8_t a, int8_t b)
{
    int sum = (int)a + (int)b;
    if (sum > 127) return 127;
    if (sum < -127) return -127;
    return (int8_t)sum;
}

static void swav_hid_out_clear(void)
{
    portENTER_CRITICAL(&s_lock);
    s_hid_out_head = 0;
    s_hid_out_tail = 0;
    portEXIT_CRITICAL(&s_lock);
}

static void swav_hid_out_enqueue_kbd(uint8_t modifier, const uint8_t keys[6])
{
    portENTER_CRITICAL(&s_lock);
    uint8_t next = (uint8_t)((s_hid_out_head + 1) % SWAV_HID_OUT_Q_SIZE);
    if (next == s_hid_out_tail) {
        s_hid_out_tail = (uint8_t)((s_hid_out_tail + 1) % SWAV_HID_OUT_Q_SIZE);
    }
    swav_hid_out_item_t *it = &s_hid_out_q[s_hid_out_head];
    it->report_id = REPORT_ID_REMOTE_KBD;
    it->len = 8;
    it->data[0] = modifier;
    it->data[1] = 0x00;
    memcpy(&it->data[2], keys, 6);
    s_hid_out_head = next;
    portEXIT_CRITICAL(&s_lock);
}

static void swav_hid_out_enqueue_mouse(uint8_t buttons, int8_t dx, int8_t dy, int8_t wheel, int8_t pan)
{
    portENTER_CRITICAL(&s_lock);
    // Coalesce consecutive relative mouse deltas when button state is unchanged
    if (s_hid_out_head != s_hid_out_tail) {
        uint8_t last = (uint8_t)((s_hid_out_head + SWAV_HID_OUT_Q_SIZE - 1) % SWAV_HID_OUT_Q_SIZE);
        swav_hid_out_item_t *prev = &s_hid_out_q[last];
        if (prev->report_id == REPORT_ID_REMOTE_MOUSE && prev->data[0] == buttons) {
            prev->data[1] = (uint8_t)clamp_i8_sum((int8_t)prev->data[1], dx);
            prev->data[2] = (uint8_t)clamp_i8_sum((int8_t)prev->data[2], dy);
            prev->data[3] = (uint8_t)clamp_i8_sum((int8_t)prev->data[3], wheel);
            prev->data[4] = (uint8_t)clamp_i8_sum((int8_t)prev->data[4], pan);
            portEXIT_CRITICAL(&s_lock);
            return;
        }
    }
    uint8_t next = (uint8_t)((s_hid_out_head + 1) % SWAV_HID_OUT_Q_SIZE);
    if (next == s_hid_out_tail) {
        s_hid_out_tail = (uint8_t)((s_hid_out_tail + 1) % SWAV_HID_OUT_Q_SIZE);
    }
    swav_hid_out_item_t *it = &s_hid_out_q[s_hid_out_head];
    it->report_id = REPORT_ID_REMOTE_MOUSE;
    it->len = 5;
    it->data[0] = buttons;
    it->data[1] = (uint8_t)dx;
    it->data[2] = (uint8_t)dy;
    it->data[3] = (uint8_t)wheel;
    it->data[4] = (uint8_t)pan;
    s_hid_out_head = next;
    portEXIT_CRITICAL(&s_lock);
}

static bool swav_hid_out_dequeue(swav_hid_out_item_t *out)
{
    bool ok = false;
    portENTER_CRITICAL(&s_lock);
    if (s_hid_out_head != s_hid_out_tail) {
        *out = s_hid_out_q[s_hid_out_tail];
        s_hid_out_tail = (uint8_t)((s_hid_out_tail + 1) % SWAV_HID_OUT_Q_SIZE);
        ok = true;
    }
    portEXIT_CRITICAL(&s_lock);
    return ok;
}

static void handle_swav_cmd(const uint8_t *payload, uint16_t len)
{
    if (len < 5 || memcmp(payload, "SWAV", 4) != 0) {
        return;
    }
    uint8_t cmd = payload[4];
    switch (cmd) {
        case SWAV_CMD_ENTER_REMOTE:
            swav_hid_out_clear();
            trigger_remote_switch(true);
            break;
        case SWAV_CMD_RETURN_GAMEPAD:
            swav_hid_out_clear();
            display_rpc_set_mic_control_mode(2); // Restore auto PTT
            trigger_remote_switch(false);
            break;
        case SWAV_CMD_RUMBLE:
            if (len >= 9) {
                uint8_t target_phys = (usb_descriptors_get_mode() == USB_GAMEPAD_MODE_REMOTE)
                                          ? s_active_remote_slot
                                          : logical_to_phys(0);
                s_slots[target_phys].rumble_left = payload[5];
                s_slots[target_phys].rumble_right = payload[6];
                uint16_t dur_ms = (uint16_t)(payload[7] | ((uint16_t)payload[8] << 8));
                s_slots[target_phys].rumble_stop_us =
                    (dur_ms > 0) ? (esp_timer_get_time() + (int64_t)dur_ms * 1000) : 0;
                s_slots[target_phys].rumble_dirty = true;
            }
            break;
        case SWAV_CMD_MIC_MODE:
            if (len >= 6) {
                display_rpc_set_mic_control_mode(payload[5]);
            }
            break;
        case SWAV_CMD_BLE_PROV:
            s_ble_prov_pending = true;
            break;
        case SWAV_CMD_HID_KEYBOARD:
            if (len >= 12) {
                swav_hid_out_enqueue_kbd(payload[5], &payload[6]);
            }
            break;
        case SWAV_CMD_HID_MOUSE:
            if (len >= 10) {
                swav_hid_out_enqueue_mouse(
                    payload[5],
                    (int8_t)payload[6],
                    (int8_t)payload[7],
                    (int8_t)payload[8],
                    (int8_t)payload[9]
                );
            }
            break;
        case SWAV_CMD_ENTER_BOOTLOADER:
            s_bootloader_reboot_us = esp_timer_get_time() + 50000;
            break;
        case SWAV_CMD_RUMBLE_SLOT:
            if (len >= 6) {
                uint8_t logical_slot = (payload[5] < STADIA_MAX_SLOTS) ? payload[5] : 0;
                uint8_t count = (len >= 7 && payload[6] > 0) ? payload[6] : (uint8_t)(logical_slot + 1);
                game_session_trigger_pulse(logical_to_phys(logical_slot), count);
            }
            break;
        case SWAV_CMD_SWAP_SLOTS:
            swap_player_slots();
            break;
        case SWAV_CMD_SET_REMOTE_SLOT:
            if (len >= 6) {
                uint8_t logical_slot = (payload[5] < STADIA_MAX_SLOTS) ? payload[5] : 0;
                s_active_remote_slot = logical_to_phys(logical_slot);
                game_session_trigger_pulse(s_active_remote_slot, 1);
            }
            break;
        case SWAV_CMD_SET_TANDEM:
            if (len >= 6) {
                set_tandem_mode(payload[5] != 0);
            }
            break;
        case SWAV_CMD_ATTEST_CHALLENGE:
            if (len >= 38) {
                hw_attest_compute(payload[5], &payload[6], &s_attest_resp);
                s_attest_resp_pending = true;
            }
            break;
        case SWAV_CMD_GET_PROFILE: {
            uint8_t target = (len >= 6 && payload[5] == SWAV_PROFILE_TARGET_XINPUT)
                                 ? SWAV_PROFILE_TARGET_XINPUT
                                 : SWAV_PROFILE_TARGET_DS4;
            build_profile_resp(target, s_profile_resp);
            s_profile_resp_pending = true;
            break;
        }
        case SWAV_CMD_SET_PROFILE:
            if (len >= 5 + sizeof(swav_gamepad_profile_t)) {
                swav_gamepad_profile_t prof;
                memcpy(&prof, &payload[5], sizeof(prof));
                apply_gamepad_profile(&prof);
            }
            break;
        default:
            break;
    }
}

void tud_hid_set_report_cb(uint8_t instance, uint8_t report_id, hid_report_type_t report_type,
                           uint8_t const *buffer, uint16_t bufsize)
{
    (void)report_type;

    uint8_t const *payload = buffer;
    uint16_t len = bufsize;
    uint8_t effective_id = report_id;

    if (effective_id == 0 && len > 0) {
        effective_id = buffer[0];
        payload = buffer + 1;
        len--;
    }

    if (effective_id == 0x05 && len >= 5) {
        uint8_t right = payload[3];
        uint8_t left = payload[4];
        if (s_tandem_mode && instance == 0) {
            for (uint8_t p = 0; p < STADIA_MAX_SLOTS; p++) {
                s_slots[p].rumble_right = right;
                s_slots[p].rumble_left = left;
                s_slots[p].rumble_stop_us = 0;
                s_slots[p].rumble_dirty = true;
            }
        } else {
            uint8_t logical = (instance < STADIA_MAX_SLOTS) ? instance : 0;
            uint8_t phys = logical_to_phys(logical);
            s_slots[phys].rumble_right = right;
            s_slots[phys].rumble_left = left;
            s_slots[phys].rumble_stop_us = 0;
            s_slots[phys].rumble_dirty = true;
        }
    } else if (effective_id == 0xF0 || effective_id == 0x20) {
        handle_swav_cmd(payload, len);
    }
}

//--------------------------------------------------------------------+
// TinyUSB UAC 2.0 Direct Callbacks (Lock-Free ISR SPSC, Zero Drop)
//--------------------------------------------------------------------+
static void update_spk_gain_from_db(int16_t vol_q8)
{
    // vol_q8 is in 1/256 dB, range -50 dB (-12800) .. 0 dB (0)
    if (vol_q8 <= -12800) {
        s_spk_gain_q15 = 0;
    } else if (vol_q8 >= 0) {
        s_spk_gain_q15 = 32768;
    } else {
        float db = (float)vol_q8 / 256.0f;
        int32_t q15 = (int32_t)(32768.0f * powf(10.0f, db / 20.0f));
        if (q15 > 32768) q15 = 32768;
        if (q15 < 0) q15 = 0;
        s_spk_gain_q15 = q15;
    }
    int pct = ((vol_q8 / 256) + 50) * 2;
    if (pct < 0) pct = 0;
    if (pct > 100) pct = 100;
    ESP_LOGI(TAG, "UAC Speaker volume: %d%% (gain_q15=%ld)", pct, (long)s_spk_gain_q15);
}

static void update_mic_gain_from_db(int16_t vol_q8)
{
    // vol_q8 is in 1/256 dB, range -12 dB (-3072) .. +24 dB (+6144)
    if (vol_q8 <= -3072) {
        s_mic_gain_q12 = 1024; // 0.25x (-12 dB)
    } else {
        if (vol_q8 > 6144) vol_q8 = 6144;
        float db = (float)vol_q8 / 256.0f;
        int32_t q12 = (int32_t)(4096.0f * powf(10.0f, db / 20.0f));
        if (q12 < 0) q12 = 0;
        if (q12 > 65536) q12 = 65536; // max 16x (+24 dB)
        s_mic_gain_q12 = q12;
    }
    ESP_LOGI(TAG, "UAC Mic gain: %+.1f dB (gain_q12=%ld)",
             (double)vol_q8 / 256.0, (long)s_mic_gain_q12);
}

void tud_audio_feedback_params_cb(uint8_t func_id, uint8_t alt_itf, audio_feedback_params_t *feedback_param)
{
    (void)func_id;
    (void)alt_itf;
    // Drive async feedback manually from our 32KB SPSC ring fill level via tud_audio_fb_set()
    feedback_param->method = AUDIO_FEEDBACK_METHOD_DISABLED;
    feedback_param->sample_freq = SAMPLE_RATE_HZ;
}

bool tud_audio_get_req_entity_cb(uint8_t rhport, tusb_control_request_t const *p_request)
{
    audio_control_request_t const *req = (audio_control_request_t const *)p_request;

    if (req->bEntityID == UAC2_ENTITY_CLOCK) {
        if (req->bControlSelector == AUDIO_CS_CTRL_SAM_FREQ) {
            if (req->bRequest == AUDIO_CS_REQ_CUR) {
                audio_control_cur_4_t curf = {(int32_t)tu_htole32(SAMPLE_RATE_HZ)};
                return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &curf, sizeof(curf));
            } else if (req->bRequest == AUDIO_CS_REQ_RANGE) {
                audio_control_range_4_n_t(1) rangef = {
                    .wNumSubRanges = tu_htole16(1),
                    .subrange[0] = {(int32_t)SAMPLE_RATE_HZ, (int32_t)SAMPLE_RATE_HZ, 0},
                };
                return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &rangef, sizeof(rangef));
            }
        } else if (req->bControlSelector == AUDIO_CS_CTRL_CLK_VALID && req->bRequest == AUDIO_CS_REQ_CUR) {
            audio_control_cur_1_t cur_valid = {.bCur = 1};
            return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &cur_valid, sizeof(cur_valid));
        }
        return false;
    }

    if (req->bEntityID == UAC2_ENTITY_SPK_FEATURE_UNIT) {
        uint8_t ch = req->bChannelNumber;
        if (ch > CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX) ch = 0;

        if (req->bControlSelector == AUDIO_FU_CTRL_MUTE && req->bRequest == AUDIO_CS_REQ_CUR) {
            audio_control_cur_1_t mute1 = {.bCur = s_uac_mute[ch]};
            return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &mute1, sizeof(mute1));
        } else if (req->bControlSelector == AUDIO_FU_CTRL_VOLUME) {
            if (req->bRequest == AUDIO_CS_REQ_RANGE) {
                audio_control_range_2_n_t(1) range_vol = {
                    .wNumSubRanges = tu_htole16(1),
                    .subrange[0] = {tu_htole16(-12800), tu_htole16(0), tu_htole16(256)}, // -50dB..0dB, 1dB step
                };
                return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &range_vol, sizeof(range_vol));
            } else if (req->bRequest == AUDIO_CS_REQ_CUR) {
                audio_control_cur_2_t cur_vol = {.bCur = tu_htole16(s_uac_vol[ch])};
                return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &cur_vol, sizeof(cur_vol));
            }
        }
    }

    if (req->bEntityID == UAC2_ENTITY_MIC_FEATURE_TERMINAL) {
        uint8_t ch = (req->bChannelNumber <= 1) ? req->bChannelNumber : 0;
        if (req->bControlSelector == AUDIO_FU_CTRL_MUTE && req->bRequest == AUDIO_CS_REQ_CUR) {
            audio_control_cur_1_t mute1 = {.bCur = s_uac_mic_mute[ch]};
            return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &mute1, sizeof(mute1));
        } else if (req->bControlSelector == AUDIO_FU_CTRL_VOLUME) {
            if (req->bRequest == AUDIO_CS_REQ_RANGE) {
                audio_control_range_2_n_t(1) range_vol = {
                    .wNumSubRanges = tu_htole16(1),
                    .subrange[0] = {tu_htole16(-3072), tu_htole16(6144), tu_htole16(256)}, // -12dB..+24dB
                };
                return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &range_vol, sizeof(range_vol));
            } else if (req->bRequest == AUDIO_CS_REQ_CUR) {
                audio_control_cur_2_t cur_vol = {.bCur = tu_htole16(s_uac_mic_vol[ch])};
                return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &cur_vol, sizeof(cur_vol));
            }
        }
    }
    return false;
}

bool tud_audio_set_req_entity_cb(uint8_t rhport, tusb_control_request_t const *p_request, uint8_t *buf)
{
    (void)rhport;
    audio_control_request_t const *req = (audio_control_request_t const *)p_request;

    if (req->bEntityID == UAC2_ENTITY_CLOCK) {
        if (req->bRequest == AUDIO_CS_REQ_CUR && req->bControlSelector == AUDIO_CS_CTRL_SAM_FREQ &&
            req->wLength == sizeof(audio_control_cur_4_t)) {
            uint32_t rate = (uint32_t)((audio_control_cur_4_t const *)buf)->bCur;
            return (rate == SAMPLE_RATE_HZ);
        }
        return false;
    }

    if (req->bEntityID == UAC2_ENTITY_SPK_FEATURE_UNIT && req->bRequest == AUDIO_CS_REQ_CUR) {
        uint8_t ch = req->bChannelNumber;
        if (ch > CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX) ch = 0;

        if (req->bControlSelector == AUDIO_FU_CTRL_MUTE && req->wLength == sizeof(audio_control_cur_1_t)) {
            s_uac_mute[ch] = ((audio_control_cur_1_t const *)buf)->bCur;
            s_spk_muted = (s_uac_mute[ch] != 0);
            ESP_LOGI(TAG, "UAC Speaker mute: %s", s_spk_muted ? "ON" : "OFF");
            return true;
        } else if (req->bControlSelector == AUDIO_FU_CTRL_VOLUME && req->wLength == sizeof(audio_control_cur_2_t)) {
            s_uac_vol[ch] = ((audio_control_cur_2_t const *)buf)->bCur;
            update_spk_gain_from_db(s_uac_vol[ch]);
            return true;
        }
    }

    if (req->bEntityID == UAC2_ENTITY_MIC_FEATURE_TERMINAL && req->bRequest == AUDIO_CS_REQ_CUR) {
        uint8_t ch = (req->bChannelNumber <= 1) ? req->bChannelNumber : 0;
        if (req->bControlSelector == AUDIO_FU_CTRL_MUTE && req->wLength == sizeof(audio_control_cur_1_t)) {
            s_uac_mic_mute[ch] = ((audio_control_cur_1_t const *)buf)->bCur;
            s_mic_muted = (s_uac_mic_mute[ch] != 0);
            ESP_LOGI(TAG, "UAC Mic mute: %s", s_mic_muted ? "ON" : "OFF");
            return true;
        } else if (req->bControlSelector == AUDIO_FU_CTRL_VOLUME && req->wLength == sizeof(audio_control_cur_2_t)) {
            s_uac_mic_vol[ch] = ((audio_control_cur_2_t const *)buf)->bCur;
            update_mic_gain_from_db(s_uac_mic_vol[ch]);
            return true;
        }
    }
    return false;
}

bool tud_audio_set_itf_close_EP_cb(uint8_t rhport, tusb_control_request_t const *p_request)
{
    (void)rhport;
    uint8_t const itf = tu_u16_low(tu_le16toh(p_request->wIndex));
    uint8_t const alt = tu_u16_low(tu_le16toh(p_request->wValue));

    if (itf == ITF_NUM_AUDIO_SPK_STREAMING && alt == 0) {
        s_spk_active = false;
        s_spk_primed = false;
        s_uac_last_rx_us = 0;
    }
    if (itf == ITF_NUM_AUDIO_MIC_STREAMING && alt == 0) {
        s_mic_active = false;
        s_mic_primed = false;
    }
    return true;
}

bool tud_audio_set_itf_cb(uint8_t rhport, tusb_control_request_t const *p_request)
{
    (void)rhport;
    uint8_t const itf = tu_u16_low(tu_le16toh(p_request->wIndex));
    uint8_t const alt = tu_u16_low(tu_le16toh(p_request->wValue));

    if (itf == ITF_NUM_AUDIO_SPK_STREAMING && alt != 0) {
        spsc_reset(&s_spk_ring);
        s_spk_primed = false;
        s_uac_last_rx_us = 0;
        s_spk_active = true;
        tud_audio_n_fb_set(0, 48U << 16); // func_id=0 (Headphone), 48.000 kHz nominal (16.16 format)
        ESP_LOGI(TAG, "Speaker interface %d-%d opened (direct ISR SPSC)", itf, alt);
    }

    if (itf == ITF_NUM_AUDIO_MIC_STREAMING && alt != 0) {
        spsc_reset(&s_mic_ring);
        s_mic_primed = false;
        s_mic_active = true;
        tu_fifo_t *in_ff = tud_audio_n_get_ep_in_ff(1); // func_id=1 (Mic)
        if (in_ff != NULL) {
            static const uint8_t zeros[64] = {0};
            uint16_t want = tu_fifo_depth(in_ff) / 2;
            while (want > 0) {
                uint16_t chunk = (want > sizeof(zeros)) ? (uint16_t)sizeof(zeros) : want;
                if (tud_audio_n_write(1, zeros, chunk) != chunk) break;
                want -= chunk;
            }
        }
        ESP_LOGI(TAG, "Microphone interface %d-%d opened (direct ISR SPSC)", itf, alt);
    }
    return true;
}

bool tud_audio_rx_done_isr(uint8_t rhport, uint16_t n_bytes_received, uint8_t func_id, uint8_t ep_out, uint8_t cur_alt_setting)
{
    (void)rhport;
    (void)n_bytes_received;
    (void)ep_out;
    (void)cur_alt_setting;

    int64_t now_us = esp_timer_get_time();
    if (s_uac_last_rx_us > 0) {
        uint32_t dt = (uint32_t)(now_us - s_uac_last_rx_us);
        if (dt > 3000) {
            s_uac_rx_gaps++;
            if (dt > s_uac_max_gap_us) s_uac_max_gap_us = dt;
        }
    }
    s_uac_last_rx_us = now_us;

    uint8_t tmp[256];
    uint16_t avail = tud_audio_n_available(func_id);
    while (avail >= 4) {
        uint16_t chunk = (avail > sizeof(tmp)) ? (uint16_t)sizeof(tmp) : avail;
        chunk &= ~3U; // preserve 4-byte stereo 16-bit sample alignment
        uint16_t got = tud_audio_n_read(func_id, tmp, chunk);
        if (got == 0) break;
        if (spsc_write(&s_spk_ring, tmp, got) < got) {
            s_spk_rb_drops++;
        }
        avail = tud_audio_n_available(func_id);
    }
    return true;
}

bool tud_audio_tx_done_isr(uint8_t rhport, uint16_t n_bytes_sent, uint8_t func_id, uint8_t ep_in, uint8_t cur_alt_setting)
{
    (void)rhport;
    (void)n_bytes_sent;
    (void)ep_in;
    (void)cur_alt_setting;

    tu_fifo_t *sw_in_fifo = tud_audio_n_get_ep_in_ff(func_id);
    if (!sw_in_fifo) return true;

    uint16_t target = tu_fifo_depth(sw_in_fifo) / 2;
    uint8_t tmp[96]; // 1ms @ 48kHz mono 16-bit
    while (tu_fifo_count(sw_in_fifo) < target) {
        size_t got = 0;
        if (s_mic_primed) {
            got = spsc_read(&s_mic_ring, tmp, sizeof(tmp));
            if (got == 0) {
                s_mic_primed = false;
            }
        }
        if (got < sizeof(tmp)) {
            memset(tmp + got, 0, sizeof(tmp) - got);
        }
        if (tud_audio_n_write(func_id, tmp, sizeof(tmp)) < sizeof(tmp)) {
            break;
        }
    }
    return true;
}

//--------------------------------------------------------------------+
// Core 1 Tasks: TinyUSB Device, DS4 HID, Opus Full-Duplex Bridge
//--------------------------------------------------------------------+
static void tusb_device_task(void *arg)
{
    (void)arg;
    while (1) {
        tud_task();
    }
}

static void save_usb_mode_pref(uint8_t pref)
{
    s_usb_mode_pref = pref;
    nvs_handle_t nvs = 0;
    if (nvs_open("stadia_usb", NVS_READWRITE, &nvs) == ESP_OK) {
        nvs_set_u8(nvs, "mode", pref);
        nvs_commit(nvs);
        nvs_close(nvs);
    }
}

static void load_usb_mode_pref(void)
{
    uint8_t pref = USB_PREF_AUTO;
    nvs_handle_t nvs = 0;
    if (nvs_open("stadia_usb", NVS_READONLY, &nvs) == ESP_OK) {
        nvs_get_u8(nvs, "mode", &pref);
        nvs_close(nvs);
    }
    if (pref > USB_PREF_XINPUT) pref = USB_PREF_AUTO;
    s_usb_mode_pref = pref;
    usb_gamepad_mode_t boot_mode = (pref == USB_PREF_XINPUT) ? USB_GAMEPAD_MODE_XINPUT : USB_GAMEPAD_MODE_DS4;
    s_last_gamepad_mode = boot_mode;
    usb_descriptors_set_mode(boot_mode);
}

typedef struct {
    uint32_t last_btn;
    uint8_t last_flags;
    int16_t last_lx;
    int16_t last_ly;
    int16_t last_rx;
    int16_t last_ry;
    uint8_t last_l2;
    uint8_t last_r2;
    uint8_t idle_div;
} vendor_tel_cache_t;

// Mode 1 Single publishes SWAV v2 telemetry on EP 0x84 (0xFF00):
// event-driven 100Hz on button/axis/flag change, 20Hz keepalive when idle.
static bool publish_mode1_vendor_hid(uint8_t hid_inst, usb_gamepad_mode_t gp_mode,
                                     uint8_t report_seq, vendor_tel_cache_t *cache)
{
    if (!tud_hid_n_ready(hid_inst)) {
        return false;
    }
    uint8_t p1_phys = logical_to_phys(0);
    uint8_t p2_phys = logical_to_phys(1);
    swav_remote_report_t rout;
    uint8_t p1_base, p1_batt, p2_base, p2_batt;
    portENTER_CRITICAL(&s_lock);
    rout = s_slots[p1_phys].remote;
    p1_base = s_slots[p1_phys].remote.flags;
    p1_batt = s_slots[p1_phys].remote.battery_pct;
    p2_base = s_slots[p2_phys].remote.flags;
    p2_batt = s_slots[p2_phys].remote.battery_pct;
    portEXIT_CRITICAL(&s_lock);

    uint8_t live_flags = build_live_slot_flags(p1_phys, rout.flags);
    bool changed = (rout.buttons != cache->last_btn) || (live_flags != cache->last_flags) ||
                   (rout.lx != cache->last_lx) || (rout.ly != cache->last_ly) ||
                   (rout.rx != cache->last_rx) || (rout.ry != cache->last_ry) ||
                   (rout.l2 != cache->last_l2) || (rout.r2 != cache->last_r2);
    if (!changed && (++cache->idle_div < 5)) {
        return false;
    }

    cache->idle_div = 0;
    cache->last_btn = rout.buttons;
    cache->last_flags = live_flags;
    cache->last_lx = rout.lx;
    cache->last_ly = rout.ly;
    cache->last_rx = rout.rx;
    cache->last_ry = rout.ry;
    cache->last_l2 = rout.l2;
    cache->last_r2 = rout.r2;

    rout.proto_ver = 0x02;
    rout.seq = report_seq;
    rout.flags = live_flags;
    rout.gamepad_mode = (uint8_t)gp_mode;
    rout.dual_meta = build_dual_meta();
    rout.p1_flags = build_live_slot_flags(p1_phys, p1_base);
    rout.p1_battery = p1_batt;
    rout.p2_flags = build_live_slot_flags(p2_phys, p2_base);
    rout.p2_battery = p2_batt;
    return tud_hid_n_report(hid_inst, 0x10, &rout, sizeof(rout));
}

static uint8_t detect_combo_type(uint32_t raw_buttons, bool remote_active)
{
    uint32_t masked = raw_buttons & COMBO_CHECK_MASK;
    if (masked == DRIVER_COMBO_MASK && !remote_active) {
        return 1; // Driver switch: L1 + R1 + Options (no Menu)
    }
    if (masked == MODE_COMBO_MASK) {
        return 2; // Mode switch: L1 + R1 + Menu (no Options)
    }
    return 0;
}

static void usb_hid_task(void *arg)
{
    (void)arg;
    uint8_t seq = 0;
    uint32_t sent_5s = 0;
    uint32_t ticks = 0;
    uint8_t active_combo_type = 0;
    uint8_t active_combo_slot = 0;
    int64_t combo_start_us = 0;
    bool combo_triggered = false;

    while (1) {
        int64_t task_now_us = esp_timer_get_time();
        usb_gamepad_mode_t cur_mode = usb_descriptors_get_mode();

        // Flush deferred gamepad profile NVS saves outside TinyUSB callbacks
        uint8_t save_mask = 0;
        portENTER_CRITICAL(&s_lock);
        save_mask = s_profile_save_mask;
        s_profile_save_mask = 0;
        portEXIT_CRITICAL(&s_lock);
        if (save_mask & (1U << 0)) {
            save_gamepad_profile(SWAV_PROFILE_TARGET_DS4);
        }
        if (save_mask & (1U << 1)) {
            save_gamepad_profile(SWAV_PROFILE_TARGET_XINPUT);
        }

        // Check 3-second manual hardware combos on raw buttons (unaffected by remap/turbo):
        // - L1 + R1 + Options (no Menu): switch driver DS4 <-> Xbox 360 (Gamepad mode only)
        // - L1 + R1 + Menu (no Options): switch mode Gamepad <-> Remote
        bool remote_active = (cur_mode == USB_GAMEPAD_MODE_REMOTE);
        uint8_t c0 = detect_combo_type(s_slots[0].raw_buttons, remote_active);
        uint8_t c1 = detect_combo_type(s_slots[1].raw_buttons, remote_active);
        uint8_t combo_type = c0 ? c0 : c1;
        uint8_t trigger_slot = c0 ? 0 : 1;

        if (combo_type == 0) {
            active_combo_type = 0;
            combo_start_us = 0;
            combo_triggered = false;
        } else if (combo_type != active_combo_type || trigger_slot != active_combo_slot) {
            active_combo_type = combo_type;
            active_combo_slot = trigger_slot;
            combo_start_us = task_now_us;
            combo_triggered = false;
        } else if (!combo_triggered && !s_mode_switch_pending &&
                   (task_now_us - combo_start_us >= 3000000LL)) {
            combo_triggered = true;
            if (combo_type == 1) {
                usb_gamepad_mode_t next_mode =
                    (cur_mode == USB_GAMEPAD_MODE_DS4)
                        ? USB_GAMEPAD_MODE_XINPUT
                        : USB_GAMEPAD_MODE_DS4;
                s_mode_switch_target = next_mode;
                s_mode_switch_dual =
                    (!s_tandem_mode) && display_rpc_is_ready_slot(0) && display_rpc_is_ready_slot(1);
                s_mode_switch_save_nvs = true;
                s_mode_switch_rumble_pulses = (next_mode == USB_GAMEPAD_MODE_XINPUT) ? 2 : 1;
                s_mode_switch_rumble_slot = trigger_slot;
                s_mode_switch_pending = true;
            } else {
                swav_hid_out_clear();
                if (!remote_active) {
                    trigger_remote_switch(true);
                    s_mode_switch_rumble_pulses = 1;
                } else {
                    display_rpc_set_mic_control_mode(2);
                    trigger_remote_switch(false);
                    s_mode_switch_rumble_pulses = 2;
                }
                s_mode_switch_rumble_slot = trigger_slot;
            }
        }

        // Dynamic Dual-Gamepad Auto-Enumeration:
        // When P2 finishes Display RPC handshake while in single-gamepad mode (and not Tandem), soft-reenumerate to dual.
        if (cur_mode != USB_GAMEPAD_MODE_REMOTE &&
            !s_tandem_mode &&
            !usb_descriptors_is_dual() &&
            !s_mode_switch_pending &&
            display_rpc_is_ready_slot(1)) {
            ESP_LOGI(TAG, ">>> Second controller ready -> auto-upgrading USB to Dual Gamepad mode <<<");
            s_mode_switch_target = cur_mode;
            s_mode_switch_dual = true;
            s_mode_switch_save_nvs = false;
            s_mode_switch_rumble_pulses = 0;
            s_mode_switch_pending = true;
        }

        // Perform clean USB soft re-enumeration when auto-detected Windows, Companion, dual upgrade, or combo triggered
        if (s_mode_switch_pending) {
            s_mode_switch_pending = false;
            usb_gamepad_mode_t target = s_mode_switch_target;
            bool target_dual = (target == USB_GAMEPAD_MODE_REMOTE) ? false : s_mode_switch_dual;
            uint8_t rumble_pulses = s_mode_switch_rumble_pulses;
            uint8_t rumble_slot = (s_mode_switch_rumble_slot < STADIA_MAX_SLOTS) ? s_mode_switch_rumble_slot : 0;
            s_mode_switch_rumble_pulses = 0;

            portENTER_CRITICAL(&s_lock);
            for (uint8_t s = 0; s < STADIA_MAX_SLOTS; s++) {
                s_slots[s].auto_turbo_latched = 0;
                s_slots[s].turbo_epoch_us = 0;
            }
            portEXIT_CRITICAL(&s_lock);

            if (s_mode_switch_save_nvs && target != USB_GAMEPAD_MODE_REMOTE) {
                save_usb_mode_pref((target == USB_GAMEPAD_MODE_XINPUT) ? USB_PREF_XINPUT : USB_PREF_DS4);
                s_last_gamepad_mode = target;
            }
            const char *tname = (target == USB_GAMEPAD_MODE_XINPUT) ? "Xbox 360 XInput" :
                                (target == USB_GAMEPAD_MODE_REMOTE) ? "StadiaWave Remote" : "DS4 HID";
            ESP_LOGI(TAG, ">>> Switching USB mode -> %s (dual=%d) <<<", tname, target_dual);
            if (rumble_pulses > 0 && s_rumble_cb) {
                for (uint8_t p = 0; p < rumble_pulses; p++) {
                    if (p > 0) vTaskDelay(pdMS_TO_TICKS(90));
                    s_rumble_cb(rumble_slot, 180, 180);
                    vTaskDelay(pdMS_TO_TICKS(140));
                    s_rumble_cb(rumble_slot, 0, 0);
                }
            }
            tud_disconnect();
            vTaskDelay(pdMS_TO_TICKS(250));
            usb_descriptors_set_mode(target);
            usb_descriptors_set_dual(target_dual);
            s_usb_mounted_us = 0;
            tud_connect();
            vTaskDelay(pdMS_TO_TICKS(100));
            continue;
        }

        if (s_ble_prov_pending) {
            s_ble_prov_pending = false;
            ble_provisioner_start_scan();
        }

        if (s_bootloader_reboot_us > 0 && esp_timer_get_time() >= s_bootloader_reboot_us) {
            s_bootloader_reboot_us = 0;
            ESP_LOGW(TAG, "Entering USB ROM download mode by SWAV command");
            tud_disconnect();
            vTaskDelay(pdMS_TO_TICKS(50));
            if (s_phy_hdl) {
                usb_del_phy(s_phy_hdl);
                s_phy_hdl = NULL;
            }
            // Route internal USB PHY back to hardware USB-Serial/JTAG (303A:1001) before download reboot
            usb_phy_config_t jtag_phy = {
                .controller = USB_PHY_CTRL_SERIAL_JTAG,
                .target = USB_PHY_TARGET_INT,
            };
            usb_phy_handle_t jtag_hdl = NULL;
            (void)usb_new_phy(&jtag_phy, &jtag_hdl);
            REG_WRITE(RTC_CNTL_OPTION1_REG, RTC_CNTL_FORCE_DOWNLOAD_BOOT);
            // Use esp_rom_software_reset_system() directly instead of esp_restart() so IDF's
            // 1-second flashboot RTC WDT is NOT armed to kick the chip out of ROM download mode.
            esp_rom_software_reset_system();
        }

        static uint8_t remote_tel_div = 0;
        cur_mode = usb_descriptors_get_mode();
        bool is_dual = usb_descriptors_is_dual();
        bool allow_gp = tud_mounted() && s_usb_mounted_us > 0 &&
                        (esp_timer_get_time() - s_usb_mounted_us >= 1500000);
        if (allow_gp) {
            if (cur_mode == USB_GAMEPAD_MODE_XINPUT) {
                swav_gamepad_profile_t prof;
                portENTER_CRITICAL(&s_lock);
                prof = s_profiles[SWAV_PROFILE_TARGET_XINPUT];
                portEXIT_CRITICAL(&s_lock);

                if (s_tandem_mode) {
                    stadia_controller_input_t eff0, eff1;
                    portENTER_CRITICAL(&s_lock);
                    stadia_controller_input_t raw0 = s_slots[0].raw_input;
                    stadia_controller_input_t raw1 = s_slots[1].raw_input;
                    apply_profile_to_input_locked(0, &raw0, &prof, task_now_us, &eff0);
                    apply_profile_to_input_locked(1, &raw1, &prof, task_now_us, &eff1);
                    portEXIT_CRITICAL(&s_lock);
                    stadia_controller_input_t merged = {
                        .buttons = eff0.buttons | eff1.buttons,
                        .lx = clamp_i16_sum(eff0.lx, eff1.lx),
                        .ly = clamp_i16_sum(eff0.ly, eff1.ly),
                        .rx = clamp_i16_sum(eff0.rx, eff1.rx),
                        .ry = clamp_i16_sum(eff0.ry, eff1.ry),
                        .l2 = (eff0.l2 > eff1.l2) ? eff0.l2 : eff1.l2,
                        .r2 = (eff0.r2 > eff1.r2) ? eff0.r2 : eff1.r2,
                    };
                    xinput_report_t xout;
                    build_ds4_and_xinput(&merged, NULL, &xout);
                    if (xinput_send_report(0, &xout)) {
                        sent_5s++;
                    }
                } else {
                    uint8_t n_logical = is_dual ? STADIA_MAX_SLOTS : 1;
                    for (uint8_t l = 0; l < n_logical; l++) {
                        uint8_t phys = logical_to_phys(l);
                        stadia_controller_input_t eff;
                        portENTER_CRITICAL(&s_lock);
                        stadia_controller_input_t raw = s_slots[phys].raw_input;
                        apply_profile_to_input_locked(phys, &raw, &prof, task_now_us, &eff);
                        portEXIT_CRITICAL(&s_lock);
                        xinput_report_t xout;
                        build_ds4_and_xinput(&eff, NULL, &xout);
                        if (xinput_send_report(l, &xout)) {
                            sent_5s++;
                        }
                    }
                }
                static vendor_tel_cache_t s_xi_tel_cache = {.last_btn = 0xFFFFFFFFU, .last_flags = 0xFFU};
                if (!is_dual && publish_mode1_vendor_hid(0, USB_GAMEPAD_MODE_XINPUT, seq, &s_xi_tel_cache)) {
                    seq++;
                    sent_5s++;
                }
            } else if (cur_mode == USB_GAMEPAD_MODE_REMOTE) {
                // Instance 1 (EP 0x84): Hardware Keyboard & Mouse reports at 200Hz (5ms)
                if (tud_hid_n_ready(1)) {
                    swav_hid_out_item_t hid_item;
                    if (swav_hid_out_dequeue(&hid_item)) {
                        if (tud_hid_n_report(1, hid_item.report_id, hid_item.data, hid_item.len)) {
                            sent_5s++;
                        }
                    }
                }
                // Instance 0 (EP 0x81): Vendor 0xFF00 SWAV v2 telemetry at 100Hz (10ms)
                if ((++remote_tel_div & 1U) == 0 && tud_hid_n_ready(0)) {
                    uint8_t act_phys = (s_active_remote_slot < STADIA_MAX_SLOTS) ? s_active_remote_slot : 0;
                    if (!display_rpc_is_ready_slot(act_phys)) {
                        uint8_t other = (uint8_t)(act_phys ^ 1U);
                        if (display_rpc_is_ready_slot(other)) {
                            s_active_remote_slot = other;
                            act_phys = other;
                            ESP_LOGI(TAG, "Active remote slot offline -> auto-fallback to phys slot %u (logical P%u)",
                                     other, (unsigned)(phys_to_logical(other) + 1));
                        }
                    }
                    uint8_t p1_phys = logical_to_phys(0);
                    uint8_t p2_phys = logical_to_phys(1);
                    swav_remote_report_t rout;
                    uint8_t p1_base, p1_batt, p2_base, p2_batt;
                    portENTER_CRITICAL(&s_lock);
                    rout = s_slots[act_phys].remote;
                    p1_base = s_slots[p1_phys].remote.flags;
                    p1_batt = s_slots[p1_phys].remote.battery_pct;
                    p2_base = s_slots[p2_phys].remote.flags;
                    p2_batt = s_slots[p2_phys].remote.battery_pct;
                    portEXIT_CRITICAL(&s_lock);

                    rout.proto_ver = 0x02;
                    rout.seq = seq++;
                    rout.flags = build_live_slot_flags(act_phys, rout.flags);
                    rout.gamepad_mode = (uint8_t)s_last_gamepad_mode;
                    rout.dual_meta = build_dual_meta();
                    rout.p1_flags = build_live_slot_flags(p1_phys, p1_base);
                    rout.p1_battery = p1_batt;
                    rout.p2_flags = build_live_slot_flags(p2_phys, p2_base);
                    rout.p2_battery = p2_batt;
                    if (tud_hid_n_report(0, 0x10, &rout, sizeof(rout))) {
                        sent_5s++;
                    }
                }
            } else if (cur_mode == USB_GAMEPAD_MODE_DS4) {
                uint8_t next_seq = seq++;
                swav_gamepad_profile_t prof;
                portENTER_CRITICAL(&s_lock);
                prof = s_profiles[SWAV_PROFILE_TARGET_DS4];
                portEXIT_CRITICAL(&s_lock);

                if (s_tandem_mode) {
                    if (tud_hid_n_ready(0)) {
                        stadia_controller_input_t eff0, eff1;
                        portENTER_CRITICAL(&s_lock);
                        stadia_controller_input_t raw0 = s_slots[0].raw_input;
                        stadia_controller_input_t raw1 = s_slots[1].raw_input;
                        apply_profile_to_input_locked(0, &raw0, &prof, task_now_us, &eff0);
                        apply_profile_to_input_locked(1, &raw1, &prof, task_now_us, &eff1);
                        portEXIT_CRITICAL(&s_lock);
                        stadia_controller_input_t merged = {
                            .buttons = eff0.buttons | eff1.buttons,
                            .lx = clamp_i16_sum(eff0.lx, eff1.lx),
                            .ly = clamp_i16_sum(eff0.ly, eff1.ly),
                            .rx = clamp_i16_sum(eff0.rx, eff1.rx),
                            .ry = clamp_i16_sum(eff0.ry, eff1.ry),
                            .l2 = (eff0.l2 > eff1.l2) ? eff0.l2 : eff1.l2,
                            .r2 = (eff0.r2 > eff1.r2) ? eff0.r2 : eff1.r2,
                        };
                        ds4_input_report_t out;
                        build_ds4_and_xinput(&merged, &out, NULL);
                        out.buttons2 = (out.buttons2 & 0x03) | (uint8_t)((next_seq & 0x3F) << 2);
                        if (tud_hid_n_report(0, 0x01, &out, sizeof(out))) {
                            sent_5s++;
                        }
                    }
                } else {
                    uint8_t n_logical = is_dual ? STADIA_MAX_SLOTS : 1;
                    for (uint8_t l = 0; l < n_logical; l++) {
                        if (!tud_hid_n_ready(l)) continue;
                        uint8_t phys = logical_to_phys(l);
                        stadia_controller_input_t eff;
                        portENTER_CRITICAL(&s_lock);
                        stadia_controller_input_t raw = s_slots[phys].raw_input;
                        apply_profile_to_input_locked(phys, &raw, &prof, task_now_us, &eff);
                        portEXIT_CRITICAL(&s_lock);
                        ds4_input_report_t out;
                        build_ds4_and_xinput(&eff, &out, NULL);

                        out.buttons2 = (out.buttons2 & 0x03) | (uint8_t)((next_seq & 0x3F) << 2);
                        if (tud_hid_n_report(l, 0x01, &out, sizeof(out))) {
                            sent_5s++;
                        }
                    }
                }
                static vendor_tel_cache_t s_ds4_tel_cache = {.last_btn = 0xFFFFFFFFU, .last_flags = 0xFFU};
                if (!is_dual && publish_mode1_vendor_hid(1, USB_GAMEPAD_MODE_DS4, next_seq, &s_ds4_tel_cache)) {
                    sent_5s++;
                }
            }
        }

        int64_t now_us = esp_timer_get_time();
        for (uint8_t phys = 0; phys < STADIA_MAX_SLOTS; phys++) {
            if (s_slots[phys].rumble_stop_us > 0 && now_us >= s_slots[phys].rumble_stop_us) {
                s_slots[phys].rumble_stop_us = 0;
                s_slots[phys].rumble_left = 0;
                s_slots[phys].rumble_right = 0;
                s_slots[phys].rumble_dirty = true;
            }
            if (s_slots[phys].rumble_dirty) {
                s_slots[phys].rumble_dirty = false;
                uint8_t l = s_slots[phys].rumble_left;
                uint8_t r = s_slots[phys].rumble_right;
                if (s_rumble_cb) {
                    s_rumble_cb(phys, l, r);
                }
            }
        }

        if (++ticks >= 500) {
            ticks = 0;
            ESP_LOGD(TAG, "HID 5s: sent=%lu, done=%lu, get_rep=%lu, updates=%lu, mounted=%d, ready=%d",
                     (unsigned long)sent_5s, (unsigned long)s_hid_done_cnt,
                     (unsigned long)s_hid_get_rep_cnt, (unsigned long)s_hid_in_updates,
                     tud_mounted(), tud_hid_ready());
            sent_5s = 0;
            s_hid_done_cnt = 0;
            s_hid_in_updates = 0;
        }

        vTaskDelay(pdMS_TO_TICKS(cur_mode == USB_GAMEPAD_MODE_REMOTE ? 5 : 10));
    }
}

static void audio_spk_tx_task(void *arg)
{
    (void)arg;

    void *enc_hd = NULL;
    esp_opus_enc_config_t enc_cfg = {
        .sample_rate = SAMPLE_RATE_HZ,
        .channel = 2,
        .bits_per_sample = 16,
        .bitrate = 64000,
        .frame_duration = ESP_OPUS_ENC_FRAME_DURATION_20_MS,
        .application_mode = ESP_OPUS_ENC_APPLICATION_LOWDELAY,
        .complexity = 0,
        .enable_fec = false,
        .enable_dtx = false,
        .enable_vbr = false,
    };

    if (esp_opus_enc_open(&enc_cfg, sizeof(enc_cfg), &enc_hd) != ESP_AUDIO_ERR_OK) {
        ESP_LOGE(TAG, "Failed to open Opus stereo encoder");
        vTaskDelete(NULL);
        return;
    }

    int in_sz = 0, out_sz = 0;
    esp_opus_enc_get_frame_size(enc_hd, &in_sz, &out_sz);
    uint8_t *spk_pcm = heap_caps_malloc(STEREO_PCM_BYTES, MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    uint8_t *spk_opus = heap_caps_malloc((size_t)out_sz, MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    if (!spk_pcm) spk_pcm = malloc(STEREO_PCM_BYTES);
    if (!spk_opus) spk_opus = malloc((size_t)out_sz);

    ESP_LOGI(TAG, "Core 1 Stereo Opus TX ready (2ch %dB->%dB, lock-free SPSC)", in_sz, out_sz);

    TickType_t last_wake = xTaskGetTickCount();
    uint32_t slot = 0;
    uint32_t spk_ts = 0;
    uint32_t spk_tx = 0, spk_reprime = 0, spk_catchup = 0;
    uint64_t enc_us_sum = 0;

    while (1) {
        // Headset TX: maintain 80ms (4-frame) center cushion locked via gently damped UAC 2.0 async feedback
        uint32_t used = spsc_used(&s_spk_ring);
        if (s_spk_active) {
            int32_t err = (int32_t)(STEREO_PCM_BYTES * 4) - (int32_t)used;
            int32_t delta = err / 32; // gentle damping to avoid CoreAudio PLL hunting
            if (delta > 1024) delta = 1024;   // ~+325 ppm max
            if (delta < -1024) delta = -1024; // ~-325 ppm min
            tud_audio_n_fb_set(0, (uint32_t)((int32_t)(48U << 16) + delta));
        }

        if (!s_spk_primed) {
            if (used >= STEREO_PCM_BYTES * 4) {
                s_spk_primed = true;
            }
        }
        if (s_spk_primed) {
            // Never encode 2 frames in one 20ms tick (prevents CPU overload spiral).
            // If backlog ever exceeds 7.5 frames, discard stale excess back to 4 frames.
            if (used >= STEREO_PCM_BYTES * 7 + (STEREO_PCM_BYTES / 2)) {
                uint32_t excess = used - (STEREO_PCM_BYTES * 4);
                excess &= ~3U;
                s_spk_ring.rd += excess;
                spk_catchup++;
            }
            if (spsc_used(&s_spk_ring) < STEREO_PCM_BYTES) {
                s_spk_primed = false;
                spk_reprime++;
            } else {
                spsc_read(&s_spk_ring, spk_pcm, STEREO_PCM_BYTES);
                if (rtc_endpoint_is_srtp_ready()) {
                    int16_t *st = (int16_t *)spk_pcm;
                    int32_t gain = s_spk_muted ? 0 : s_spk_gain_q15;
                    if (gain != 32768) {
                        for (int i = 0; i < FRAME_SAMPLES * 2; i++) {
                            st[i] = (int16_t)(((int32_t)st[i] * gain) >> 15);
                        }
                    }
                    esp_audio_enc_in_frame_t inf = {.buffer = spk_pcm, .len = STEREO_PCM_BYTES};
                    esp_audio_enc_out_frame_t outf = {.buffer = spk_opus, .len = (uint32_t)out_sz};
                    int64_t t0 = esp_timer_get_time();
                    esp_audio_err_t eerr = esp_opus_enc_process(enc_hd, &inf, &outf);
                    enc_us_sum += (uint64_t)(esp_timer_get_time() - t0);
                    if (eerr == ESP_AUDIO_ERR_OK && outf.encoded_bytes > 0) {
                        rtc_endpoint_send_audio_opus(spk_opus, outf.encoded_bytes, spk_ts);
                        spk_ts += FRAME_SAMPLES;
                        spk_tx++;
                    }
                }
            }
        }

        slot++;
        if ((slot % 250) == 0) {
            uint32_t drops = s_spk_rb_drops;
            uint32_t gaps = s_uac_rx_gaps;
            uint32_t max_gap = s_uac_max_gap_us;
            s_spk_rb_drops = 0;
            s_uac_rx_gaps = 0;
            s_uac_max_gap_us = 0;
            if (drops > 0 || spk_reprime > 0 || gaps > 0 || spk_catchup > 0) {
                ESP_LOGW(TAG, "Audio glitch 5s: rb_drops=%lu, reprime=%lu, catchup=%lu, isr_gaps=%lu (max=%.1fms), fill=%luB (enc=%.1fms)",
                         (unsigned long)drops, (unsigned long)spk_reprime, (unsigned long)spk_catchup,
                         (unsigned long)gaps, (double)max_gap / 1000.0,
                         (unsigned long)spsc_used(&s_spk_ring),
                         spk_tx ? (double)enc_us_sum / spk_tx / 1000.0 : 0.0);
            }
            if (spk_tx > 0) {
                ESP_LOGD(TAG, "SpkTX 5s: frames=%lu (%.1fms)",
                         (unsigned long)spk_tx, (double)enc_us_sum / spk_tx / 1000.0);
            }
            spk_tx = spk_reprime = spk_catchup = 0;
            enc_us_sum = 0;
        }
        vTaskDelayUntil(&last_wake, pdMS_TO_TICKS(20));
    }
}

static void audio_mic_rx_task(void *arg)
{
    (void)arg;

    void *dec_hd = NULL;
    esp_opus_dec_cfg_t dec_cfg = {
        .sample_rate = SAMPLE_RATE_HZ,
        .channel = 1,
        .frame_duration = ESP_OPUS_DEC_FRAME_DURATION_20_MS,
        .self_delimited = false,
    };

    if (esp_opus_dec_open(&dec_cfg, sizeof(dec_cfg), &dec_hd) != ESP_AUDIO_ERR_OK) {
        ESP_LOGE(TAG, "Failed to open Opus mic decoder");
        vTaskDelete(NULL);
        return;
    }

    uint8_t *mic_opus = heap_caps_malloc(384, MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    uint8_t *mic_pcm = heap_caps_malloc(MONO_PCM_BYTES, MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    if (!mic_opus) mic_opus = malloc(384);
    if (!mic_pcm) mic_pcm = malloc(MONO_PCM_BYTES);
    uint32_t mic_queued = 0;

    ESP_LOGI(TAG, "Core 0 Mono Opus Mic RX ready (48kHz mono, cross-core lock-free SPSC)");

    while (1) {
        size_t mop_len = 0;
        bool got_any = false;
        while (rtc_endpoint_recv_mic_opus(mic_opus, 384, &mop_len)) {
            got_any = true;
            esp_audio_dec_in_raw_t raw = {.buffer = mic_opus, .len = (uint32_t)mop_len};
            esp_audio_dec_out_frame_t decf = {.buffer = mic_pcm, .len = MONO_PCM_BYTES};
            esp_audio_dec_info_t info = {0};
            if (esp_opus_dec_decode(dec_hd, &raw, &decf, &info) == ESP_AUDIO_ERR_OK) {
                uint32_t out_bytes = decf.decoded_size > 0 ? decf.decoded_size : MONO_PCM_BYTES;
                if (s_mic_mute_frames > 0) {
                    s_mic_mute_frames--;
                    memset(mic_pcm, 0, out_bytes);
                } else if (s_mic_muted) {
                    memset(mic_pcm, 0, out_bytes);
                } else {
                    // Apply digital mic pickup gain (default +12 dB = 4.0x in Q12) with int16 saturation
                    int32_t gain = s_mic_gain_q12;
                    if (gain != 4096) {
                        int16_t *samples = (int16_t *)mic_pcm;
                        uint32_t n_samp = out_bytes / 2;
                        for (uint32_t i = 0; i < n_samp; i++) {
                            int32_t v = ((int32_t)samples[i] * gain) >> 12;
                            if (v > 32767) v = 32767;
                            else if (v < -32768) v = -32768;
                            samples[i] = (int16_t)v;
                        }
                    }
                }
                if (spsc_write(&s_mic_ring, mic_pcm, out_bytes) == out_bytes) {
                    if (!s_mic_primed) {
                        mic_queued++;
                        if (mic_queued >= 3) {
                            s_mic_primed = true;
                            mic_queued = 0;
                        }
                    }
                }
            }
        }
        vTaskDelay(pdMS_TO_TICKS(got_any ? 5 : 10));
    }
}

typedef struct {
    SemaphoreHandle_t done_sem;
    esp_err_t ret;
} usb_core1_init_t;

static void usb_core1_init_task(void *arg)
{
    usb_core1_init_t *ctx = (usb_core1_init_t *)arg;
    // Pin USB PHY + TinyUSB ISR to Core 1 so USB OTG ISR, TinyUSB task, and HID task share Core 1
    usb_phy_config_t phy_conf = {
        .controller = USB_PHY_CTRL_OTG,
        .otg_mode = USB_OTG_MODE_DEVICE,
        .target = USB_PHY_TARGET_INT,
    };
    esp_err_t err = usb_new_phy(&phy_conf, &s_phy_hdl);
    if (err == ESP_OK) {
        if (tusb_init()) {
            BaseType_t ok = xTaskCreatePinnedToCore(tusb_device_task, "TinyUSB", 4096, NULL, 5, NULL, 1);
            ctx->ret = (ok == pdPASS) ? ESP_OK : ESP_FAIL;
        } else {
            ctx->ret = ESP_FAIL;
        }
    } else {
        ctx->ret = err;
    }
    xSemaphoreGive(ctx->done_sem);
    vTaskDelete(NULL);
}

esp_err_t usb_bridge_init(void)
{
    load_usb_mode_pref();
    load_gamepad_profiles();
    // Keep 32KB speaker ring in PSRAM, but place 16KB mic ring in internal SRAM so
    // Core 1 1ms UAC Mic ISR and Core 0 Opus decode never contend with Core 1 Stereo Opus on the PSRAM bus.
    s_spk_ring.buf = heap_caps_calloc(1, SPK_RING_SIZE, MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
    s_spk_ring.mask = SPK_RING_SIZE - 1U;
    s_mic_ring.buf = heap_caps_calloc(1, MIC_RING_SIZE, MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    bool mic_in_sram = (s_mic_ring.buf != NULL);
    if (!s_mic_ring.buf) {
        s_mic_ring.buf = heap_caps_calloc(1, MIC_RING_SIZE, MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
    }
    s_mic_ring.mask = MIC_RING_SIZE - 1U;
    if (!s_spk_ring.buf || !s_mic_ring.buf) {
        return ESP_ERR_NO_MEM;
    }

    usb_core1_init_t init_ctx = {
        .done_sem = xSemaphoreCreateBinary(),
        .ret = ESP_FAIL,
    };
    if (!init_ctx.done_sem) {
        return ESP_ERR_NO_MEM;
    }
    xTaskCreatePinnedToCore(usb_core1_init_task, "usb_init", 4096, &init_ctx, 5, NULL, 1);
    xSemaphoreTake(init_ctx.done_sem, portMAX_DELAY);
    vSemaphoreDelete(init_ctx.done_sem);
    if (init_ctx.ret != ESP_OK) {
        return init_ctx.ret;
    }

    // usb_hid_task writes NVS on manual DS4<->XInput mode toggle, so its 4KB stack must live in internal SRAM.
    // Keep usb_hid at prio 3 (< opus_spk_tx prio 4) so HID telemetry never preempts 20ms stereo Opus encoding.
    xTaskCreatePinnedToCore(usb_hid_task, "usb_hid", 4096, NULL, 3, NULL, 1);
    // Place 48KB Stereo encoder stack in internal SRAM for zero-catchup encoding, falling back to PSRAM if tight.
    bool spk_stack_sram = (xTaskCreatePinnedToCore(audio_spk_tx_task, "opus_spk_tx", 49152, NULL, 4, NULL, 1) == pdPASS);
    if (!spk_stack_sram) {
        xTaskCreatePinnedToCoreWithCaps(audio_spk_tx_task, "opus_spk_tx", 49152, NULL, 4, NULL, 1,
                                        MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
    }
    xTaskCreatePinnedToCore(audio_mic_rx_task, "opus_mic_rx", 20480, NULL, 3, NULL, 0);
    ESP_LOGI(TAG, "USB Bridge initialized (mic_ring=%s, spk_stack=%s, free_internal=%luB)",
             mic_in_sram ? "SRAM" : "PSRAM",
             spk_stack_sram ? "SRAM" : "PSRAM",
             (unsigned long)heap_caps_get_free_size(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT));
    return ESP_OK;
}
