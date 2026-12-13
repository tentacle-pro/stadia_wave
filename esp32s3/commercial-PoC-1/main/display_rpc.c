#include "display_rpc.h"
#include "game_session.h"
#include "rtc_endpoint.h"
#include "session_signaling.h"
#include "usb_bridge.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "controller_message.pb.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "pb_decode.h"
#include "pb_encode.h"
#include "rpc_message.pb.h"

static const char *TAG = "disp_rpc";

typedef struct {
    char *buf;
    size_t cap;
} str_dec_t;

typedef struct {
    uint8_t *buf;
    size_t cap;
    size_t len;
} bytes_dec_t;

typedef struct {
    const uint8_t *data;
    size_t len;
} bytes_enc_t;

typedef struct {
    volatile bool ready;
    uint32_t next_ticket;
    uint32_t get_state_ticket;
    stadia_controller_input_t last_input;
    bool mic_enabled;
    uint32_t prev_buttons;
    bool was_dtls;
    int64_t dtls_up_us;
    int64_t last_probe_us;
} disp_slot_t;

static disp_slot_t s_slots[STADIA_MAX_SLOTS];
static volatile uint8_t s_mic_ctrl_mode = 2; // 0=off, 1=on, 2=auto PTT (P1 only)
static display_rpc_input_cb_t s_input_cb = NULL;

static bool dec_str_cb(pb_istream_t *stream, const pb_field_t *field, void **arg)
{
    (void)field;
    str_dec_t *c = (str_dec_t *)(*arg);
    size_t n = stream->bytes_left;
    if (!c || !c->buf || c->cap == 0) {
        return pb_read(stream, NULL, n);
    }
    size_t k = n < c->cap - 1 ? n : c->cap - 1;
    if (k > 0 && !pb_read(stream, (pb_byte_t *)c->buf, k)) {
        return false;
    }
    c->buf[k] = '\0';
    if (n > k) {
        return pb_read(stream, NULL, n - k);
    }
    return true;
}

static bool dec_bytes_cb(pb_istream_t *stream, const pb_field_t *field, void **arg)
{
    (void)field;
    bytes_dec_t *c = (bytes_dec_t *)(*arg);
    size_t n = stream->bytes_left;
    if (!c || !c->buf || n > c->cap) {
        return pb_read(stream, NULL, n);
    }
    if (n > 0 && !pb_read(stream, (pb_byte_t *)c->buf, n)) {
        return false;
    }
    c->len = n;
    return true;
}

static bool enc_bytes_cb(pb_ostream_t *stream, const pb_field_t *field, void *const *arg)
{
    const bytes_enc_t *c = (const bytes_enc_t *)(*arg);
    if (!c || !c->data || c->len == 0) return true;
    return pb_encode_tag_for_field(stream, field) &&
           pb_encode_string(stream, (const pb_byte_t *)c->data, c->len);
}

static bool enc_str_cb(pb_ostream_t *stream, const pb_field_t *field, void *const *arg)
{
    const char *s = (const char *)(*arg);
    if (!s) return true;
    return pb_encode_tag_for_field(stream, field) &&
           pb_encode_string(stream, (const pb_byte_t *)s, strlen(s));
}

static esp_err_t send_rpc_request(uint8_t slot, const gotham_display_DisplayToController *dtc, uint32_t *out_ticket)
{
    if (slot >= STADIA_MAX_SLOTS) return ESP_ERR_INVALID_ARG;
    disp_slot_t *s = &s_slots[slot];

    uint8_t *inner = malloc(256);
    uint8_t *outer = malloc(320);
    if (!inner || !outer) {
        free(inner);
        free(outer);
        return ESP_ERR_NO_MEM;
    }

    pb_ostream_t is = pb_ostream_from_buffer(inner, 256);
    if (!pb_encode(&is, gotham_display_DisplayToController_fields, dtc)) {
        ESP_LOGE(TAG, "[slot %u] DisplayToController encode failed: %s", slot, PB_GET_ERROR(&is));
        free(inner);
        free(outer);
        return ESP_FAIL;
    }

    uint32_t ticket = ++s->next_ticket;
    bytes_enc_t pay_ctx = {.data = inner, .len = is.bytes_written};

    gotham_rpc_RpcMessage rpc = gotham_rpc_RpcMessage_init_zero;
    rpc.which_payload = gotham_rpc_RpcMessage_request_tag;
    rpc.payload.request.has_ticket = true;
    rpc.payload.request.ticket = ticket;
    rpc.payload.request.payload.funcs.encode = enc_bytes_cb;
    rpc.payload.request.payload.arg = &pay_ctx;

    pb_ostream_t os = pb_ostream_from_buffer(outer, 320);
    esp_err_t ret = ESP_FAIL;
    if (pb_encode(&os, gotham_rpc_RpcMessage_fields, &rpc)) {
        ret = rtc_endpoint_send_wire(slot, WIRE_ID_DC_RPC_DISPLAY, outer, os.bytes_written);
        if (out_ticket) *out_ticket = ticket;
    } else {
        ESP_LOGE(TAG, "[slot %u] RpcMessage encode failed: %s", slot, PB_GET_ERROR(&os));
    }

    free(inner);
    free(outer);
    return ret;
}

static esp_err_t send_raw_rpc_response(uint8_t slot, uint32_t ticket, gotham_rpc_StatusCode code,
                                       const uint8_t *dtc_bytes, size_t dtc_len)
{
    if (slot >= STADIA_MAX_SLOTS) return ESP_ERR_INVALID_ARG;
    uint8_t *outer = malloc(dtc_len + 96);
    if (!outer) return ESP_ERR_NO_MEM;

    bytes_enc_t pay_ctx = {.data = dtc_bytes, .len = dtc_len};
    gotham_rpc_RpcMessage rpc = gotham_rpc_RpcMessage_init_zero;
    rpc.which_payload = gotham_rpc_RpcMessage_response_tag;
    rpc.payload.response.has_ticket = true;
    rpc.payload.response.ticket = ticket;
    rpc.payload.response.has_code = true;
    rpc.payload.response.code = code;
    rpc.payload.response.error_message.funcs.encode = enc_str_cb;
    rpc.payload.response.error_message.arg = (void *)"";
    if (dtc_bytes && dtc_len > 0) {
        rpc.payload.response.payload.funcs.encode = enc_bytes_cb;
        rpc.payload.response.payload.arg = &pay_ctx;
    }

    pb_ostream_t os = pb_ostream_from_buffer(outer, dtc_len + 96);
    esp_err_t ret = ESP_FAIL;
    if (pb_encode(&os, gotham_rpc_RpcMessage_fields, &rpc)) {
        ret = rtc_endpoint_send_wire(slot, WIRE_ID_DC_RPC_DISPLAY, outer, os.bytes_written);
    }
    free(outer);
    return ret;
}

static esp_err_t send_rpc_response(uint8_t slot, uint32_t ticket, gotham_rpc_StatusCode code,
                                   const gotham_display_DisplayToController *dtc)
{
    if (!dtc) {
        return send_raw_rpc_response(slot, ticket, code, NULL, 0);
    }
    uint8_t *inner = malloc(256);
    if (!inner) return ESP_ERR_NO_MEM;
    pb_ostream_t is = pb_ostream_from_buffer(inner, 256);
    esp_err_t ret = ESP_FAIL;
    if (pb_encode(&is, gotham_display_DisplayToController_fields, dtc)) {
        ret = send_raw_rpc_response(slot, ticket, code, inner, is.bytes_written);
    }
    free(inner);
    return ret;
}

static bool read_proto_field_hdr(pb_istream_t *is, uint32_t *field_num, uint32_t *wire_type)
{
    uint64_t tag = 0;
    if (!pb_decode_varint(is, &tag)) {
        return false;
    }
    *field_num = (uint32_t)(tag >> 3);
    *wire_type = (uint32_t)(tag & 0x07);
    return true;
}

static bool extract_oneof_submsg(const uint8_t *buf, size_t len,
                                 uint32_t *out_tag, const uint8_t **out_sub, size_t *out_sub_len)
{
    pb_istream_t is = pb_istream_from_buffer(buf, len);
    uint32_t fnum = 0, wtype = 0;
    if (!read_proto_field_hdr(&is, &fnum, &wtype) || wtype != PB_WT_STRING) {
        return false;
    }
    uint64_t slen = 0;
    if (!pb_decode_varint(&is, &slen) || slen > is.bytes_left) {
        return false;
    }
    *out_tag = fnum;
    *out_sub = buf + (len - is.bytes_left);
    *out_sub_len = (size_t)slen;
    return true;
}

static void handle_controller_to_display_req(uint8_t slot, uint32_t ticket, const uint8_t *buf, size_t len)
{
    disp_slot_t *s = &s_slots[slot];
    uint32_t variant = 0;
    const uint8_t *sub = NULL;
    size_t sub_len = 0;
    if (!extract_oneof_submsg(buf, len, &variant, &sub, &sub_len)) {
        ESP_LOGW(TAG, "[slot %u] CTD req extract failed (len=%zu)", slot, len);
        return;
    }

    if (variant == gotham_display_ControllerToDisplay_get_current_time_tag) {
        gotham_display_GetCurrentTimeRequest req = gotham_display_GetCurrentTimeRequest_init_zero;
        pb_istream_t is = pb_istream_from_buffer(sub, sub_len);
        if (pb_decode(&is, gotham_display_GetCurrentTimeRequest_fields, &req)) {
            gotham_display_DisplayToController dtc = gotham_display_DisplayToController_init_zero;
            dtc.has_current_time = true;
            dtc.current_time.has_controller_time_us = true;
            dtc.current_time.controller_time_us = req.controller_time_us;
            dtc.current_time.has_display_time_us = true;
            dtc.current_time.display_time_us = 1764300000000000LL + esp_timer_get_time();
            send_rpc_response(slot, ticket, gotham_rpc_StatusCode_OK, &dtc);
        }
    } else if (variant == gotham_display_ControllerToDisplay_keepalive_tag) {
        send_rpc_response(slot, ticket, gotham_rpc_StatusCode_OK, NULL);
    } else if (variant == gotham_display_ControllerToDisplay_disconnect_tag) {
        gotham_display_DisconnectRequest dreq = gotham_display_DisconnectRequest_init_zero;
        pb_istream_t is = pb_istream_from_buffer(sub, sub_len);
        pb_decode(&is, gotham_display_DisconnectRequest_fields, &dreq);
        ESP_LOGW(TAG, "[slot %u] Controller DisconnectRequest (reason=%lu)", slot, (unsigned long)dreq.reason);
        send_rpc_response(slot, ticket, gotham_rpc_StatusCode_OK, NULL);
        s->ready = false;
        usb_bridge_reset_slot(slot);
    } else if (variant == gotham_display_ControllerToDisplay_proxy_request_tag) {
        uint8_t *body = malloc(1024);
        uint8_t *dtc_out = malloc(640);
        if (body && dtc_out) {
            bytes_dec_t bctx = {.buf = body, .cap = 1024, .len = 0};
            gotham_display_ProxyRequest preq = gotham_display_ProxyRequest_init_zero;
            preq.body.funcs.decode = dec_bytes_cb;
            preq.body.arg = &bctx;
            pb_istream_t is = pb_istream_from_buffer(sub, sub_len);
            size_t dtc_len = 0;
            if (pb_decode(&is, gotham_display_ProxyRequest_fields, &preq) &&
                game_session_handle_proxy_request(slot, body, bctx.len, dtc_out, 640, &dtc_len)) {
                send_raw_rpc_response(slot, ticket, gotham_rpc_StatusCode_OK, dtc_out, dtc_len);
            } else {
                send_rpc_response(slot, ticket, gotham_rpc_StatusCode_INTERNAL, NULL);
            }
        } else {
            send_rpc_response(slot, ticket, gotham_rpc_StatusCode_RESOURCE_EXHAUSTED, NULL);
        }
        free(body);
        free(dtc_out);
    } else {
        ESP_LOGD(TAG, "[slot %u] Unhandled CTD request variant=%lu (ticket=%lu)",
                 slot, (unsigned long)variant, (unsigned long)ticket);
        send_rpc_response(slot, ticket, gotham_rpc_StatusCode_UNIMPLEMENTED, NULL);
    }
}

static void handle_controller_to_display_resp(uint8_t slot, uint32_t ticket, gotham_rpc_StatusCode code,
                                              const uint8_t *buf, size_t len)
{
    disp_slot_t *s = &s_slots[slot];
    if (ticket == s->get_state_ticket) {
        if (code != gotham_rpc_StatusCode_OK) {
            ESP_LOGW(TAG, "[slot %u] GetControllerStateResponse err=%d (retrying)", slot, (int)code);
            return;
        }
        uint32_t variant = 0;
        const uint8_t *sub = NULL;
        size_t sub_len = 0;
        if (!extract_oneof_submsg(buf, len, &variant, &sub, &sub_len) ||
            variant != gotham_display_ControllerToDisplay_controller_state_tag) {
            ESP_LOGW(TAG, "[slot %u] GetControllerStateResponse unexpected variant=%lu", slot, (unsigned long)variant);
            return;
        }

        gotham_display_GetControllerStateResponse *st =
            calloc(1, sizeof(gotham_display_GetControllerStateResponse));
        if (!st) return;

        char dev_id[48] = {0};
        char mfg[32] = {0};
        char prod[24] = {0};
        char hw[16] = {0};
        char fw[16] = {0};
        char serial[16] = {0};
        str_dec_t d_dev = {dev_id, sizeof(dev_id)};
        str_dec_t d_mfg = {mfg, sizeof(mfg)};
        str_dec_t d_prod = {prod, sizeof(prod)};
        str_dec_t d_hw = {hw, sizeof(hw)};
        str_dec_t d_fw = {fw, sizeof(fw)};
        str_dec_t d_ser = {serial, sizeof(serial)};

        st->device_id.funcs.decode = dec_str_cb;
        st->device_id.arg = &d_dev;
        st->f12.funcs.decode = dec_str_cb;
        st->f12.arg = &d_mfg;
        st->f14.funcs.decode = dec_str_cb;
        st->f14.arg = &d_prod;
        st->f15.funcs.decode = dec_str_cb;
        st->f15.arg = &d_hw;
        st->f16.funcs.decode = dec_str_cb;
        st->f16.arg = &d_fw;
        st->f17.funcs.decode = dec_str_cb;
        st->f17.arg = &d_ser;

        pb_istream_t is = pb_istream_from_buffer(sub, sub_len);
        if (pb_decode(&is, gotham_display_GetControllerStateResponse_fields, st)) {
            s->last_input.headset_plugged = st->f4;
            s->ready = true;
            ESP_LOGI(TAG, ">>> [slot %u] MILESTONE: Display Link READY! <<<", slot);
            ESP_LOGI(TAG, "  [slot %u] HW: mfg='%s', prod='%s', hw='%s', fw='%s', serial='%s', headset=%d",
                     slot, mfg, prod, hw, fw, serial, s->last_input.headset_plugged);
            if (slot == 0) {
                ESP_LOGI(TAG, "[slot 0] Sending StartGame + AudioMode(2) [P1 Audio + PTT Mic ready]");
                display_rpc_send_start_game(0, "stadia-wave-01");
                display_rpc_send_set_audio_mode(0, 2, true);
            } else {
                ESP_LOGI(TAG, "[slot %u] Sending StartGame + AudioMode(0) [P2 muted, P1-only audio policy]", slot);
                display_rpc_send_start_game(slot, "stadia-wave-02");
                display_rpc_send_set_audio_mode(slot, 0, false);
            }
            if (s_input_cb) {
                s_input_cb(slot, &s->last_input);
            }
        }
        free(st);
    } else {
        ESP_LOGI(TAG, "[slot %u] RPC Response ticket=%lu, code=%d, len=%zu",
                 slot, (unsigned long)ticket, (int)code, len);
    }
}

static void handle_controller_to_display_notif(uint8_t slot, const uint8_t *buf, size_t len)
{
    disp_slot_t *s = &s_slots[slot];
    uint32_t variant = 0;
    const uint8_t *sub = NULL;
    size_t sub_len = 0;
    if (!extract_oneof_submsg(buf, len, &variant, &sub, &sub_len)) {
        return;
    }

    pb_istream_t is = pb_istream_from_buffer(sub, sub_len);
    if (variant == gotham_display_ControllerToDisplay_message3_tag) {
        gotham_display_Message3 m = gotham_display_Message3_init_zero;
        if (pb_decode(&is, gotham_display_Message3_fields, &m)) {
            s->last_input.buttons = m.f1;
            s->last_input.lx = (int16_t)m.f2;
            s->last_input.ly = (int16_t)m.f3;
            s->last_input.rx = (int16_t)m.f4;
            s->last_input.ry = (int16_t)m.f5;
            s->last_input.l2 = (uint8_t)m.f6;
            s->last_input.r2 = (uint8_t)m.f7;

            // Standard PTT on P1 (slot 0) only: hold Assistant (bit 10) to talk
            if (slot == 0) {
                bool asst_now = (m.f1 & (1U << 10)) != 0;
                bool asst_prev = (s->prev_buttons & (1U << 10)) != 0;
                if (s_mic_ctrl_mode == 2 && asst_now != asst_prev && s->ready) {
                    s->mic_enabled = asst_now;
                    if (s->mic_enabled) {
                        usb_bridge_notify_mic_start();
                    }
                    ESP_LOGI(TAG, "[slot 0] PTT Assistant %s -> Controller Mic %s",
                             asst_now ? "PRESSED" : "RELEASED",
                             s->mic_enabled ? "ON" : "OFF");
                    display_rpc_send_set_microphone(0, s->mic_enabled);
                }
            }
            s->prev_buttons = m.f1;

            if (s_input_cb) {
                s_input_cb(slot, &s->last_input);
            } else {
                ESP_LOGI(TAG, "[slot %u] Input: btn=0x%05lx L=(%d,%d) R=(%d,%d) trig=(%u,%u)",
                         slot, (unsigned long)s->last_input.buttons,
                         s->last_input.lx, s->last_input.ly,
                         s->last_input.rx, s->last_input.ry,
                         s->last_input.l2, s->last_input.r2);
            }
        }
    } else if (variant == gotham_display_ControllerToDisplay_audio_configuration_changed_tag) {
        gotham_display_AudioConfigurationChanged ac = gotham_display_AudioConfigurationChanged_init_zero;
        if (pb_decode(&is, gotham_display_AudioConfigurationChanged_fields, &ac)) {
            s->last_input.headset_plugged = (ac.mode != 0);
            ESP_LOGI(TAG, "[slot %u] Headset jack: %s (mode=%lu)",
                     slot, s->last_input.headset_plugged ? "PLUGGED" : "UNPLUGGED",
                     (unsigned long)ac.mode);
            if (s_input_cb) s_input_cb(slot, &s->last_input);
        }
    } else if (variant == gotham_display_ControllerToDisplay_notification10_tag) {
        gotham_display_FloatValue fv = gotham_display_FloatValue_init_zero;
        if (pb_decode(&is, gotham_display_FloatValue_fields, &fv)) {
            s->last_input.battery_level = fv.value;
            ESP_LOGI(TAG, "[slot %u] Battery: %.0f%%", slot, s->last_input.battery_level * 100.0f);
            if (s_input_cb) s_input_cb(slot, &s->last_input);
        }
    }
}

static void on_wire_rx(uint8_t slot, uint16_t msg_id, const uint8_t *payload, size_t len)
{
    if (slot >= STADIA_MAX_SLOTS) return;
    if (msg_id != WIRE_ID_DC_RPC_CTRL && msg_id != WIRE_ID_DC_RPC_DISPLAY) {
        ESP_LOGD(TAG, "[slot %u] Non-display WireHeader2 id=0x%04x, len=%zu", slot, msg_id, len);
        return;
    }

    uint32_t rpc_tag = 0;
    const uint8_t *sub = NULL;
    size_t sub_len = 0;
    if (!extract_oneof_submsg(payload, len, &rpc_tag, &sub, &sub_len)) {
        ESP_LOGW(TAG, "[slot %u] RpcMessage extract failed (len=%zu)", slot, len);
        return;
    }

    uint8_t *inner = malloc(1024);
    if (!inner) return;
    bytes_dec_t pay_ctx = {.buf = inner, .cap = 1024, .len = 0};
    pb_istream_t is = pb_istream_from_buffer(sub, sub_len);

    if (rpc_tag == gotham_rpc_RpcMessage_request_tag) {
        gotham_rpc_RpcRequest req = gotham_rpc_RpcRequest_init_zero;
        req.payload.funcs.decode = dec_bytes_cb;
        req.payload.arg = &pay_ctx;
        if (pb_decode(&is, gotham_rpc_RpcRequest_fields, &req)) {
            handle_controller_to_display_req(slot, req.ticket, inner, pay_ctx.len);
        }
    } else if (rpc_tag == gotham_rpc_RpcMessage_response_tag) {
        gotham_rpc_RpcResponse resp = gotham_rpc_RpcResponse_init_zero;
        resp.payload.funcs.decode = dec_bytes_cb;
        resp.payload.arg = &pay_ctx;
        if (pb_decode(&is, gotham_rpc_RpcResponse_fields, &resp)) {
            handle_controller_to_display_resp(slot, resp.ticket, resp.code, inner, pay_ctx.len);
        }
    } else if (rpc_tag == gotham_rpc_RpcMessage_notification_tag) {
        gotham_rpc_RpcNotification notif = gotham_rpc_RpcNotification_init_zero;
        notif.payload.funcs.decode = dec_bytes_cb;
        notif.payload.arg = &pay_ctx;
        if (pb_decode(&is, gotham_rpc_RpcNotification_fields, &notif)) {
            handle_controller_to_display_notif(slot, inner, pay_ctx.len);
        }
    }

    free(inner);
}

static void display_rpc_task(void *arg)
{
    (void)arg;
    while (1) {
        int64_t now = esp_timer_get_time();

        for (uint8_t slot = 0; slot < STADIA_MAX_SLOTS; slot++) {
            disp_slot_t *s = &s_slots[slot];
            bool dtls = rtc_endpoint_is_dtls_connected_slot(slot);

            if (!dtls) {
                s->was_dtls = false;
                s->ready = false;
                continue;
            }

            if (!s->was_dtls) {
                s->was_dtls = true;
                s->dtls_up_us = now;
                s->last_probe_us = 0;
            }

            bool can_start = session_signaling_is_discovery_resolved(slot) || (now - s->dtls_up_us >= 1500000);
            if (can_start && !s->ready && (s->last_probe_us == 0 || now - s->last_probe_us >= 1500000)) {
                s->last_probe_us = now;
                gotham_display_DisplayToController dtc = gotham_display_DisplayToController_init_zero;
                dtc.has_get_controller_state = true;
                dtc.get_controller_state.has_display_supports_send_log_report = true;
                dtc.get_controller_state.display_supports_send_log_report = false;
                ESP_LOGI(TAG, "[slot %u] Sending GetControllerStateRequest...", slot);
                send_rpc_request(slot, &dtc, &s->get_state_ticket);
            }
        }

        vTaskDelay(pdMS_TO_TICKS(100));
    }
}

esp_err_t display_rpc_start(void)
{
    memset(s_slots, 0, sizeof(s_slots));
    rtc_endpoint_set_wire_rx_cb(on_wire_rx);
    xTaskCreatePinnedToCore(display_rpc_task, "disp_rpc", 6144, NULL, 5, NULL, 0);
    return ESP_OK;
}

bool display_rpc_is_ready_slot(uint8_t slot)
{
    if (slot >= STADIA_MAX_SLOTS) return false;
    return s_slots[slot].ready;
}

bool display_rpc_is_ready(void)
{
    for (int i = 0; i < STADIA_MAX_SLOTS; i++) {
        if (s_slots[i].ready) return true;
    }
    return false;
}

void display_rpc_reset_slot(uint8_t slot)
{
    if (slot >= STADIA_MAX_SLOTS) return;
    disp_slot_t *s = &s_slots[slot];
    s->ready = false;
    s->was_dtls = false;
    s->mic_enabled = false;
    s->prev_buttons = 0;
    memset(&s->last_input, 0, sizeof(s->last_input));
    ESP_LOGI(TAG, "[slot %u] Display RPC state reset", slot);
}

bool display_rpc_is_mic_active(void)
{
    return s_slots[0].mic_enabled;
}

void display_rpc_set_mic_control_mode(uint8_t mode)
{
    s_mic_ctrl_mode = (mode <= 2) ? mode : 2;
    disp_slot_t *s0 = &s_slots[0];
    if (!s0->ready) return;
    if (s_mic_ctrl_mode == 0) {
        s0->mic_enabled = false;
        display_rpc_send_set_microphone(0, false);
    } else if (s_mic_ctrl_mode == 1) {
        s0->mic_enabled = true;
        usb_bridge_notify_mic_start();
        display_rpc_send_set_microphone(0, true);
    } else if (s0->mic_enabled && ((s0->last_input.buttons & (1U << 10)) == 0)) {
        s0->mic_enabled = false;
        display_rpc_send_set_microphone(0, false);
    }
}

void display_rpc_set_input_cb(display_rpc_input_cb_t cb)
{
    s_input_cb = cb;
}

esp_err_t display_rpc_send_set_audio_mode(uint8_t slot, uint32_t mode, bool f3)
{
    gotham_display_DisplayToController dtc = gotham_display_DisplayToController_init_zero;
    dtc.has_set_audio_mode = true;
    dtc.set_audio_mode.has_mode = true;
    dtc.set_audio_mode.mode = mode;
    dtc.set_audio_mode.has_f3 = true;
    dtc.set_audio_mode.f3 = f3;
    return send_rpc_request(slot, &dtc, NULL);
}

esp_err_t display_rpc_send_set_microphone(uint8_t slot, bool enabled)
{
    gotham_display_DisplayToController dtc = gotham_display_DisplayToController_init_zero;
    dtc.has_set_microphone = true;
    dtc.set_microphone.has_value = true;
    dtc.set_microphone.value = enabled;
    return send_rpc_request(slot, &dtc, NULL);
}

esp_err_t display_rpc_send_start_game(uint8_t slot, const char *game_key)
{
    gotham_display_DisplayToController dtc = gotham_display_DisplayToController_init_zero;
    dtc.has_start_game = true;
    dtc.start_game.value.funcs.encode = enc_str_cb;
    dtc.start_game.value.arg = (void *)(game_key ? game_key : "stadia-wave-01");
    dtc.start_game.has_number = true;
    dtc.start_game.number = (uint32_t)(slot + 1);
    return send_rpc_request(slot, &dtc, NULL);
}
