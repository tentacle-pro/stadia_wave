#include "usb_bridge.h"
#include "rtc_endpoint.h"

#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "esp_audio_dec.h"
#include "esp_audio_enc.h"
#include "esp_log.h"
#include "esp_private/usb_phy.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "impl/esp_opus_dec.h"
#include "impl/esp_opus_enc.h"
#include "tusb.h"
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

static portMUX_TYPE s_lock = portMUX_INITIALIZER_UNLOCKED;
static ds4_input_report_t s_report = {
    .lx = 128,
    .ly = 128,
    .rx = 128,
    .ry = 128,
    .buttons0 = 0x08,
};
static usb_rumble_cb_t s_rumble_cb = NULL;
static volatile uint8_t s_rumble_left = 0;
static volatile uint8_t s_rumble_right = 0;
static volatile bool s_rumble_dirty = false;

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

void usb_bridge_update_input(const stadia_controller_input_t *in)
{
    if (!in) return;
    s_hid_in_updates++;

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

    portENTER_CRITICAL(&s_lock);
    s_report = next;
    portEXIT_CRITICAL(&s_lock);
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
    ESP_LOGI(TAG, "USB Mounted on host (DS4 HID + UAC 2.0)");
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
        return 15;
    }
    if (report_id == 0xA3 && reqlen >= 48) {
        memset(buffer, 0, 48);
        memcpy(buffer, "Nov 28 2026", 11);
        memcpy(buffer + 16, "21:30:00", 8);
        return 48;
    }
    return 0;
}

void tud_hid_set_report_cb(uint8_t instance, uint8_t report_id, hid_report_type_t report_type,
                           uint8_t const *buffer, uint16_t bufsize)
{
    (void)instance;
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
        s_rumble_right = payload[3];
        s_rumble_left = payload[4];
        s_rumble_dirty = true;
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

static void usb_hid_task(void *arg)
{
    (void)arg;
    uint8_t seq = 0;
    uint32_t sent_5s = 0;
    uint32_t ticks = 0;

    while (1) {
        bool allow_hid = tud_mounted() && s_usb_mounted_us > 0 &&
                         (esp_timer_get_time() - s_usb_mounted_us >= 2000000);
        if (allow_hid && tud_hid_ready()) {
            ds4_input_report_t out;
            portENTER_CRITICAL(&s_lock);
            out = s_report;
            portEXIT_CRITICAL(&s_lock);

            out.buttons2 = (out.buttons2 & 0x03) | (uint8_t)((seq++ & 0x3F) << 2);
            if (tud_hid_report(0x01, &out, sizeof(out))) {
                sent_5s++;
            }
        }

        if (s_rumble_dirty) {
            s_rumble_dirty = false;
            uint8_t l = s_rumble_left;
            uint8_t r = s_rumble_right;
            if (s_rumble_cb) {
                s_rumble_cb(l, r);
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

        vTaskDelay(pdMS_TO_TICKS(10));
    }
}

static void audio_duplex_task(void *arg)
{
    (void)arg;

    void *enc_hd = NULL;
    void *dec_hd = NULL;
    esp_opus_enc_config_t enc_cfg = {
        .sample_rate = SAMPLE_RATE_HZ,
        .channel = 2,
        .bits_per_sample = 16,
        .bitrate = 128000,
        .frame_duration = ESP_OPUS_ENC_FRAME_DURATION_20_MS,
        .application_mode = ESP_OPUS_ENC_APPLICATION_LOWDELAY,
        .complexity = 0,
        .enable_fec = false,
        .enable_dtx = false,
        .enable_vbr = false,
    };
    esp_opus_dec_cfg_t dec_cfg = {
        .sample_rate = SAMPLE_RATE_HZ,
        .channel = 1,
        .frame_duration = ESP_OPUS_DEC_FRAME_DURATION_20_MS,
        .self_delimited = false,
    };

    if (esp_opus_enc_open(&enc_cfg, sizeof(enc_cfg), &enc_hd) != ESP_AUDIO_ERR_OK ||
        esp_opus_dec_open(&dec_cfg, sizeof(dec_cfg), &dec_hd) != ESP_AUDIO_ERR_OK) {
        ESP_LOGE(TAG, "Failed to open Opus encoder/decoder");
        vTaskDelete(NULL);
        return;
    }

    int in_sz = 0, out_sz = 0;
    esp_opus_enc_get_frame_size(enc_hd, &in_sz, &out_sz);
    uint8_t *spk_pcm = malloc(STEREO_PCM_BYTES);
    uint8_t *spk_opus = malloc((size_t)out_sz);
    uint8_t *mic_opus = malloc(384);
    uint8_t *mic_pcm = malloc(MONO_PCM_BYTES);

    ESP_LOGI(TAG, "Core 1 Opus Audio Bridge ready (enc=2ch stereo %dB->%dB, dec=48kHz mono, lock-free SPSC)", in_sz, out_sz);

    TickType_t last_wake = xTaskGetTickCount();
    uint32_t slot = 0;
    uint32_t spk_ts = 0;
    uint32_t mic_ok = 0, mic_err = 0, spk_tx = 0, mic_queued = 0, spk_reprime = 0, spk_catchup = 0;
    uint64_t enc_us_sum = 0, dec_us_sum = 0;

    while (1) {
        // 1. Headset TX: maintain 60ms (3-frame) cushion locked via UAC 2.0 async feedback
        uint32_t used = spsc_used(&s_spk_ring);
        if (s_spk_active) {
            // Smooth proportional feedback (16.16 format, nominal 48.000 kHz = 48 << 16)
            // Target fill = 3 frames (11520 B = 60 ms). Positive error -> request slightly faster rate.
            int32_t err = (int32_t)(STEREO_PCM_BYTES * 3) - (int32_t)used;
            int32_t delta = err / 4; // +/-3840B (+/-20ms) -> +/-960 (~+/-300 ppm)
            if (delta > 8192) delta = 8192;
            if (delta < -8192) delta = -8192;
            tud_audio_fb_set((uint32_t)((int32_t)(48U << 16) + delta));
        }

        if (!s_spk_primed) {
            if (used >= STEREO_PCM_BYTES * 3) {
                s_spk_primed = true;
            }
        }
        if (s_spk_primed) {
            int max_frames = (used >= STEREO_PCM_BYTES * 6) ? 2 : 1;
            if (max_frames == 2) spk_catchup++;
            int sent_this_tick = 0;
            while (sent_this_tick < max_frames) {
                if (spsc_used(&s_spk_ring) < STEREO_PCM_BYTES) {
                    if (sent_this_tick == 0) {
                        s_spk_primed = false;
                        spk_reprime++;
                    }
                    break;
                }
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
                sent_this_tick++;
            }
        }

        // 2. Mic RX: SRTP -> Opus Dec -> Lock-Free SPSC Mic Ring (48kHz mono, 60ms prime)
        size_t mop_len = 0;
        while (rtc_endpoint_recv_mic_opus(mic_opus, 384, &mop_len)) {
            esp_audio_dec_in_raw_t raw = {.buffer = mic_opus, .len = (uint32_t)mop_len};
            esp_audio_dec_out_frame_t decf = {.buffer = mic_pcm, .len = MONO_PCM_BYTES};
            esp_audio_dec_info_t info = {0};
            int64_t t0 = esp_timer_get_time();
            esp_audio_err_t derr = esp_opus_dec_decode(dec_hd, &raw, &decf, &info);
            dec_us_sum += (uint64_t)(esp_timer_get_time() - t0);
            if (derr == ESP_AUDIO_ERR_OK) {
                uint32_t out_bytes = decf.decoded_size > 0 ? decf.decoded_size : MONO_PCM_BYTES;
                if (s_mic_mute_frames > 0) {
                    s_mic_mute_frames--;
                    memset(mic_pcm, 0, out_bytes);
                }
                if (spsc_write(&s_mic_ring, mic_pcm, out_bytes) == out_bytes) {
                    mic_ok++;
                    if (!s_mic_primed) {
                        mic_queued++;
                        if (mic_queued >= 3) {
                            s_mic_primed = true;
                            mic_queued = 0;
                        }
                    }
                }
            } else {
                mic_err++;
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
            if (mic_ok > 0 || mic_err > 0 || spk_tx > 0) {
                static int s_stereo_info_cnt = 2;
                if (spk_tx >= 200 && s_stereo_info_cnt > 0) {
                    s_stereo_info_cnt--;
                    ESP_LOGI(TAG, "Stereo Audio 5s: SpkTX=%lu (%.1fms), MicOK=%lu (%.1fms), MicErr=%lu",
                             (unsigned long)spk_tx,
                             spk_tx ? (double)enc_us_sum / spk_tx / 1000.0 : 0.0,
                             (unsigned long)mic_ok,
                             mic_ok ? (double)dec_us_sum / mic_ok / 1000.0 : 0.0,
                             (unsigned long)mic_err);
                } else {
                    ESP_LOGD(TAG, "Audio 5s: SpkTX=%lu (%.1fms), MicOK=%lu (%.1fms), MicErr=%lu",
                             (unsigned long)spk_tx,
                             spk_tx ? (double)enc_us_sum / spk_tx / 1000.0 : 0.0,
                             (unsigned long)mic_ok,
                             mic_ok ? (double)dec_us_sum / mic_ok / 1000.0 : 0.0,
                             (unsigned long)mic_err);
                }
            }
            spk_tx = mic_ok = mic_err = spk_reprime = spk_catchup = 0;
            enc_us_sum = dec_us_sum = 0;
        }
        vTaskDelayUntil(&last_wake, pdMS_TO_TICKS(20));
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
    s_spk_ring.buf = calloc(1, SPK_RING_SIZE);
    s_spk_ring.mask = SPK_RING_SIZE - 1U;
    s_mic_ring.buf = calloc(1, MIC_RING_SIZE);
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

    xTaskCreatePinnedToCoreWithCaps(usb_hid_task, "usb_hid", 4096, NULL, 4, NULL, 1,
                                    MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
    xTaskCreatePinnedToCoreWithCaps(audio_duplex_task, "opus_duplex", 49152, NULL, 3, NULL, 1,
                                    MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
    ESP_LOGI(TAG, "USB Bridge initialized (DS4 HID + Direct ISR SPSC UAC 2.0 + Core 1 Opus)");
    return ESP_OK;
}
