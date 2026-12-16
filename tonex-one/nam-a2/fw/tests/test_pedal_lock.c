/* Host unit tests for Pedal Lock (fw/pedal_ui.c, v1.3.70, chadt927), built with the host gcc:
 *   sh fw/tests/run_host_tests.sh
 * With the lock on, the knobs and ALT do nothing, and at level 2 the footswitch neither; a touched
 * control blinks the lights red; holding ALT 3 s unlocks (reported to OpenRig, saved); nothing held
 * through a change of the lock acts when let go, and the knobs act from where they are after it. */
#include <stdio.h>
#include <string.h>

#include "../pedal_ui.c"

/* ---- stubs ---------------------------------------------------------------------------- */
static dsp_state_t g_st;
dsp_state_t *dsp_state(void) { return &g_st; }
void dsp_set_fx_enable(uint8_t block, uint8_t en) { (void)block; (void)en; }
uint16_t dsp_valid_slot_mask(void) { return 0xFFFFu; }
void board_led_set(int led, int r, int g, int b) { (void)led; (void)r; (void)g; (void)b; }
void board_led_set_rgb15(int led, uint8_t r, uint8_t g, uint8_t b) { (void)led; (void)r; (void)g; (void)b; }
static uint8_t g_led[4];
void board_led_color_idx(int led, uint8_t c) { if (led >= 0 && led < 4) g_led[led] = c; }
static tuner_state_t g_tuner;
const tuner_state_t *tuner_state(void) { return &g_tuner; }
void tuner_set_active(int on) { (void)on; }
uint32_t usb_host_midi_generation(void) { return 0u; }
void looper_select_next(void) {}
uint8_t looper_selected(void) { return 0u; }
void looper_select(uint8_t i) { (void)i; }
void looper_tone_knob(int band, float pos) { (void)band; (void)pos; }
void looper_sel_knob(float pos) { (void)pos; }
void looper_alt_begin(float bass, float mid) { (void)bass; (void)mid; }
int looper_alt_turn(int knob, float pos) { (void)knob; (void)pos; return 0; }
void looper_stomp_press(uint32_t tick) { (void)tick; }
void looper_stomp_hold(uint32_t ticks) { (void)ticks; }
void looper_stomp_release(uint32_t ticks) { (void)ticks; }
void looper_stomp_to_tuner(void) {}
void looper_send_state(void) {}
void looper_draw_leds(uint32_t tick) { (void)tick; }

static int g_knob_calls, g_saves, g_lock_reports, g_last_lock_report = -1;
static void h_cc(uint8_t cc, uint8_t v) {
    if (cc == PARAM_PEDAL_LOCK) { g_lock_reports++; g_last_lock_report = v; }
}
static void h_none(void) {}
static void h_slot(int s) { (void)s; }
static void h_knob(dsp_state_t *st, uint8_t k, float p, int f) { (void)st; (void)k; (void)p; (void)f; g_knob_calls++; }
static uint8_t h_save(void) { g_saves++; return 1u; }
static int h_ready(void) { return 0; }
static void h_autosave(void) {}

/* ---- helpers -------------------------------------------------------------------------- */
static int g_failed;
#define CHECK(cond) do { if (!(cond)) { printf("  FAIL %s:%d  %s\n", __FILE__, __LINE__, #cond); g_failed = 1; } } while (0)

static board_controls_t g_ctrl;
static uint32_t g_tick;
static void run(uint32_t ticks) { for (uint32_t k = 0; k < ticks; k++) pedal_ui_tick(&g_ctrl, ++g_tick, 0); }
static void tap_alt(void) { g_ctrl.alt_pressed = 1; run(8); g_ctrl.alt_pressed = 0; run(80); }
static void tap_stomp(void) { g_ctrl.stomp_pressed = 1; run(8); g_ctrl.stomp_pressed = 0; run(80); }
static void turn_bass(float to) { for (int k = 0; k < 20; k++) { g_ctrl.bass += (to - g_ctrl.bass) / 4.0f; run(1); } g_ctrl.bass = to; run(5); }
static int all_red(void) { return g_led[0] == 2u && g_led[1] == 2u && g_led[2] == 2u && g_led[3] == 2u; }
/* The lights blinked `colour` within the next `ticks` */
static int blinks(uint8_t colour, uint32_t ticks) {
    for (uint32_t k = 0; k < ticks; k++) {
        run(1);
        if (g_led[0] == colour && g_led[1] == colour && g_led[2] == colour && g_led[3] == colour) return 1;
    }
    return 0;
}

static void reset(uint8_t stomp_mode, uint8_t lock) {
    memset(&g_st, 0, sizeof g_st);
    memset(&g_ctrl, 0, sizeof g_ctrl);
    memset(g_led, 7, sizeof g_led);
    g_ctrl.bass = g_ctrl.mid = g_ctrl.treble = g_ctrl.volume = 0.5f;
    g_st.stomp_mode = stomp_mode;
    g_st.pedal_lock = lock;
    g_knob_calls = g_saves = g_lock_reports = 0;
    g_last_lock_report = -1;
    g_tick = 1000u;
    pedal_ui_host_t h = { h_cc, h_none, h_none, h_slot, h_none, h_none, h_knob, h_save, h_ready, h_autosave, h_none, h_none };
    pedal_ui_init(&h, &g_ctrl);
    run(100);
    g_lock_cue = 0u;
}

/* ---- tests ---------------------------------------------------------------------------- */
static void unlocked_the_controls_work_as_before(void) {
    printf("unlocked_the_controls_work_as_before\n");
    reset(1u, 0u); /* Stomp Bypass: a tap bypasses */
    turn_bass(0.9f);
    CHECK(g_knob_calls > 0);
    tap_alt();
    CHECK(g_st.alt_layer == 1u);
    tap_stomp();
    CHECK(g_st.bypass == 1u);
}

static void level_1_locks_knobs_and_alt_not_the_footswitch(void) {
    printf("level_1_locks_knobs_and_alt_not_the_footswitch\n");
    reset(1u, 1u);
    turn_bass(0.9f);
    CHECK(g_knob_calls == 0);
    CHECK(blinks(2u, 20));          /* touched: red */
    run(60);
    tap_alt();
    CHECK(g_st.alt_layer == 0u);
    tap_stomp();
    CHECK(g_st.bypass == 1u);       /* the footswitch still works */
    /* ALT + footswitch would switch the footswitch mode: not while ALT is locked */
    g_ctrl.alt_pressed = 1; run(5); tap_stomp(); g_ctrl.alt_pressed = 0; run(20);
    CHECK(g_st.stomp_mode == 1u);
    CHECK(g_st.bypass == 0u);       /* that tap was an ordinary tap */
}

static void level_2_locks_the_footswitch_too(void) {
    printf("level_2_locks_the_footswitch_too\n");
    reset(1u, 2u);
    tap_stomp();
    CHECK(g_st.bypass == 0u);
    g_ctrl.stomp_pressed = 1; run(320); g_ctrl.stomp_pressed = 0; run(10); /* nor the 3 s hold */
    CHECK(g_st.bypass == 0u);
    g_ctrl.stomp_pressed = 1;
    CHECK(blinks(2u, 20));
    g_ctrl.stomp_pressed = 0; run(10);
}

static void holding_alt_3s_unlocks_reports_and_saves(void) {
    printf("holding_alt_3s_unlocks_reports_and_saves\n");
    reset(1u, 2u);
    g_ctrl.alt_pressed = 1;
    run(150);
    CHECK(g_st.pedal_lock == 2u);
    CHECK(all_red() || blinks(2u, 20)); /* red while held */
    run(160);
    CHECK(g_st.pedal_lock == 0u);
    CHECK(g_lock_reports == 1 && g_last_lock_report == 0);
    CHECK(g_saves == 1);
    CHECK(blinks(0u, 20));              /* green */
    /* still held after unlocking: no MIDI learn, no layer switch when let go */
    run(100);
    CHECK(g_alt_learn_mode == 0u && g_alt_show_mode == 0u);
    g_ctrl.alt_pressed = 0; run(20);
    CHECK(g_st.alt_layer == 0u);
    tap_alt();
    CHECK(g_st.alt_layer == 1u);        /* and ALT works again */
    tap_stomp();
    CHECK(g_st.bypass == 1u);
}

static void a_short_alt_hold_does_not_unlock(void) {
    printf("a_short_alt_hold_does_not_unlock\n");
    reset(0u, 1u);
    for (int k = 0; k < 4; k++) { g_ctrl.alt_pressed = 1; run(250); g_ctrl.alt_pressed = 0; run(30); }
    CHECK(g_st.pedal_lock == 1u);
    CHECK(g_lock_reports == 0 && g_saves == 0);
}

static void knobs_act_from_where_they_are_after_unlocking(void) {
    printf("knobs_act_from_where_they_are_after_unlocking\n");
    reset(0u, 1u);
    turn_bass(0.1f);                 /* moved while locked */
    CHECK(g_knob_calls == 0);
    g_st.pedal_lock = 0u;            /* unlocked by OpenRig or CC 44 */
    run(5);
    CHECK(g_knob_calls == 0);        /* no jump from the old position */
    turn_bass(0.4f);
    CHECK(g_knob_calls > 0);
}

static void a_press_held_through_a_lock_change_does_nothing_when_let_go(void) {
    printf("a_press_held_through_a_lock_change_does_nothing_when_let_go\n");
    /* footswitch held while the lock comes on (level 2), let go while locked */
    reset(1u, 0u);
    g_ctrl.stomp_pressed = 1; run(5);
    g_st.pedal_lock = 2u; run(5);
    g_ctrl.stomp_pressed = 0; run(10);
    CHECK(g_st.bypass == 0u);
    /* held while it goes off, let go after */
    reset(1u, 2u);
    g_ctrl.stomp_pressed = 1; run(5);
    g_st.pedal_lock = 0u; run(5);
    g_ctrl.stomp_pressed = 0; run(10);
    CHECK(g_st.bypass == 0u);
    tap_stomp();
    CHECK(g_st.bypass == 1u);
    /* ALT held while the lock comes on: no layer switch when let go */
    reset(0u, 0u);
    g_ctrl.alt_pressed = 1; run(5);
    g_st.pedal_lock = 1u; run(5);
    g_ctrl.alt_pressed = 0; run(10);
    CHECK(g_st.alt_layer == 0u);
}

int main(void) {
    unlocked_the_controls_work_as_before();
    level_1_locks_knobs_and_alt_not_the_footswitch();
    level_2_locks_the_footswitch_too();
    holding_alt_3s_unlocks_reports_and_saves();
    a_short_alt_hold_does_not_unlock();
    knobs_act_from_where_they_are_after_unlocking();
    a_press_held_through_a_lock_change_does_nothing_when_let_go();
    printf(g_failed ? "test_pedal_lock: FAILED\n" : "test_pedal_lock: all passed\n");
    return g_failed;
}
