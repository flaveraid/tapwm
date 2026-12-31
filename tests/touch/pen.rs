use super::*;
use smithay::{
    backend::input::{TabletToolCapabilities, TabletToolDescriptor, TabletToolType},
    wayland::tablet_manager::TabletDescriptor,
};
use tapwm::input::{Axes, PenEvent};

/// The lower button on the side of a pen, from linux/input-event-codes.h.
const BTN_STYLUS: u32 = 0x14b;

/// The pen at a place, with nothing else to tell.
fn pen(rig: &Rig, x: f64, y: f64) -> PenEvent {
    PenEvent {
        tool: TabletToolDescriptor {
            tool_type: TabletToolType::Pen,
            hardware_serial: 1,
            hardware_id_wacom: 0,
            capabilities: TabletToolCapabilities::PRESSURE | TabletToolCapabilities::TILT,
        },
        digitizer: TabletDescriptor {
            name: "Pretend pen".into(),
            usb_id: None,
            syspath: None,
        },
        pos: (x, y).into(),
        time: rig.time,
        axes: Axes::default(),
    }
}

fn pen_to(rig: &mut Rig, x: f64, y: f64) {
    let event = pen(rig, x, y);
    rig.app.pen_moved(&event);
}

/// What the app was told since the last time.
fn news(rig: &mut Rig, client: &Client) -> Vec<String> {
    rig.settle();
    std::mem::take(&mut client.log.lock().unwrap().events)
}

/// The surface that the mouse pointer is on, and whether a button holds it there.
fn pointer(rig: &Rig) -> (bool, bool) {
    let pointer = &rig.app.input.pointer;
    (pointer.current_focus().is_some(), pointer.is_grabbed())
}

#[test]
fn pens_draw_in_apps_that_ask_for_them() {
    let mut rig = Rig::new(1);
    let red = rig.open(RED);
    let dialog = open_dialog(&mut rig, GREEN, Dialog::Drawing);

    // Above the dialog, and then on it. The app keeps the pen beyond its edge.
    pen_to(&mut rig, 250.0, 160.0);
    assert_eq!(news(&mut rig, &dialog), ["near", "at 50 10"]);
    let mut event = pen(&rig, 260.0, 160.0);
    event.axes.pressure = Some(0.2);
    event.axes.tilt = Some((30.0, -10.0));
    rig.app.pen_down(&event);
    pen_to(&mut rig, 100.0, 160.0);
    let event = pen(&rig, 100.0, 160.0);
    rig.app.pen_up(&event);
    let stroke = ["at 60 10", "pressure 13107", "tilt 30 -10", "down"];
    let stroke = stroke.into_iter().chain(["at -100 10", "up"]);
    assert_eq!(news(&mut rig, &dialog), stroke.collect::<Vec<_>>());
    assert_eq!(pointer(&rig), (false, false));
    assert!(dialog.focused());

    // The window below did not ask for pens, so there it is a mouse.
    pen_to(&mut rig, 100.0, 160.0);
    assert_eq!(news(&mut rig, &dialog), ["far"]);
    assert_eq!(pointer(&rig), (true, false));
    let event = pen(&rig, 100.0, 160.0);
    rig.app.pen_down(&event);
    assert_eq!(pointer(&rig), (true, true));
    rig.app.pen_up(&event);
    assert_eq!(pointer(&rig), (true, false));
    rig.until("the window below", |_| red.focused());
    rig.app.pen_left(rig.time);
    assert_eq!(pointer(&rig), (false, false));

    // Losing the pen lets go of its button as well.
    let event = pen(&rig, 250.0, 160.0);
    let state = ButtonState::Pressed;
    rig.app.pen_button(&event, BTN_STYLUS, state);
    rig.app.pen_left(rig.time);
    let button = ["near", "at 50 10", "button +331", "button -331", "far"];
    assert_eq!(news(&mut rig, &dialog), button);

    // Nothing of the session gets it while the screen is locked.
    rig.app.pen_down(&event);
    let _locker = lock(&mut rig);
    let lost = ["near", "at 50 10", "down", "up", "far"];
    assert_eq!(news(&mut rig, &dialog), lost);
    rig.app.pen_down(&event);
    assert_eq!(pointer(&rig), (true, true));
    rig.app.pen_up(&event);
    assert!(news(&mut rig, &dialog).is_empty());
}

#[test]
fn pens_drag_floating_windows() {
    let mut rig = Rig::new(1);
    let _red = rig.open(RED);
    let dialog = open_dialog(&mut rig, GREEN, Dialog::Drawing);
    let place = |rig: &mut Rig, corner: [i32; 2]| {
        let [x, y] = corner;
        rig.until("the dialog to be there", |rig| {
            place_of(rig, GREEN) == [x, x + 199, y, y + 99]
        });
    };

    // By the handle, which is just above the dialog.
    let event = pen(&rig, 310.0, 141.0);
    rig.app.pen_down(&event);
    pen_to(&mut rig, 340.0, 161.0);
    place(&mut rig, [230, 170]);
    let event = pen(&rig, 340.0, 161.0);
    rig.app.pen_up(&event);
    assert!(news(&mut rig, &dialog).is_empty());

    // By its title bar, if the app says so.
    let event = pen(&rig, 250.0, 180.0);
    rig.app.pen_down(&event);
    dialog.run(|client, _| {
        let toplevel = client.toplevel.as_ref().unwrap();
        toplevel._move(client.seat.as_ref().unwrap(), 0);
    });
    let taken = ["near", "at 20 10", "down", "up", "far"];
    assert_eq!(news(&mut rig, &dialog), taken);
    pen_to(&mut rig, 220.0, 190.0);
    place(&mut rig, [200, 180]);
    let event = pen(&rig, 220.0, 190.0);
    rig.app.pen_up(&event);
    pen_to(&mut rig, 220.0, 200.0);
    rig.settle();
    place(&mut rig, [200, 180]);
}
