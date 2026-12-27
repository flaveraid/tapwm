//! Tells `tap-profile` how long the graphics chip works on what tapwm draws.
//!
//! Drawing only puts work into a queue, so how long that takes says little about the work itself.
//! The chip can write down the time when it gets to a place in the queue, though, which is what
//! this asks for before and after a step.

use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::{c_void, CStr},
};

use smithay::backend::{
    egl::{ffi::egl, get_proc_address},
    renderer::{
        gles::{
            ffi::{self, types::GLuint, Gles2},
            GlesRenderer,
        },
        pixman::PixmanRenderer,
        Renderer,
    },
};
use tap_profile::{Time, Track};

// From GL_EXT_disjoint_timer_query.
const EXTENSION: &str = "GL_EXT_disjoint_timer_query";
const TIMESTAMP: u32 = 0x8E28;
const DISJOINT: u32 = 0x8FBB;

/// More steps than this do not wait for their times. The chip is at most a few frames behind.
const MOST_WAITING: usize = 256;

/// Something that draws, and can say how long that takes.
pub trait Timed: Renderer {
    /// Do a step, and note how long it took if someone records.
    fn timed<T>(&mut self, name: &'static str, step: impl FnOnce(&mut Self) -> T) -> T {
        let _span = tap_profile::span(name);
        step(self)
    }
}

/// This draws on the processor.
impl Timed for PixmanRenderer {}

impl Timed for GlesRenderer {
    fn timed<T>(&mut self, name: &'static str, step: impl FnOnce(&mut Self) -> T) -> T {
        if !tap_profile::is_on() {
            return step(self);
        }
        let _span = tap_profile::span(name);
        let begin = with_clock(self, |clock, gl| clock.begin(gl)).flatten();
        let result = step(self);
        if let Some(begin) = begin {
            with_clock(self, |clock, gl| clock.end(gl, name, begin));
        }
        result
    }
}

/// Use the clock of the chip, if it has one.
///
/// Reaching it takes the renderer off the window that it draws to, which is the case while tapwm runs
/// in one. It is put back, as the frame could not be shown otherwise.
#[allow(unsafe_code)]
fn with_clock<T>(
    renderer: &mut GlesRenderer,
    what: impl FnOnce(&mut Clock, &Gles2) -> T,
) -> Option<T> {
    // SAFETY: these only read what is current in this thread.
    let (display, context, window) = unsafe {
        (
            egl::GetCurrentDisplay(),
            egl::GetCurrentContext(),
            egl::GetCurrentSurface(egl::DRAW as i32),
        )
    };
    let result = use_clock(renderer, what);
    if window != egl::NO_SURFACE {
        // SAFETY: all three were current in this thread a moment ago, and nothing removed them.
        unsafe { egl::MakeCurrent(display, window, window, context) };
    }
    result
}

fn use_clock<T>(
    renderer: &mut GlesRenderer,
    what: impl FnOnce(&mut Clock, &Gles2) -> T,
) -> Option<T> {
    // It goes away together with the renderer.
    let known = renderer.egl_context().user_data();
    if known.get::<RefCell<Option<Clock>>>().is_none() {
        let clock = renderer.with_context(Clock::new).ok()?;
        let known = renderer.egl_context().user_data();
        known.insert_if_missing(|| RefCell::new(clock));
    }
    let known = renderer.egl_context().user_data();
    let cell = known.get::<RefCell<Option<Clock>>>()?;
    // Taken out, because the renderer is needed as well.
    let mut clock = cell.take()?;
    let result = renderer.with_context(|gl| what(&mut clock, gl)).ok();
    let known = renderer.egl_context().user_data();
    known.get::<RefCell<Option<Clock>>>()?.replace(Some(clock));
    result
}

type QueryCounter = unsafe extern "system" fn(GLuint, u32);
type GetQueryObject = unsafe extern "system" fn(GLuint, u32, *mut u64);

/// A place in the queue, and by how much our clock is ahead of the one of the chip.
struct Begin {
    query: GLuint,
    ahead: i128,
}

/// A step that the chip may not have done yet.
struct Waiting {
    name: &'static str,
    begin: Begin,
    end: GLuint,
}

struct Clock {
    query_counter: QueryCounter,
    get_query_object: GetQueryObject,
    /// The oldest first.
    waiting: VecDeque<Waiting>,
    unused: Vec<GLuint>,
}

#[allow(unsafe_code)]
impl Clock {
    fn new(gl: &Gles2) -> Option<Self> {
        // SAFETY: the context is current, and the text is valid for as long as it exists.
        let extensions = unsafe {
            let text = gl.GetString(ffi::EXTENSIONS);
            if text.is_null() {
                return None;
            }
            CStr::from_ptr(text.cast()).to_string_lossy()
        };
        // The rest is from OpenGL ES 3.
        let is_there = extensions.split(' ').any(|name| name == EXTENSION)
            && gl.GenQueries.is_loaded()
            && gl.GetInteger64v.is_loaded()
            && gl.GetQueryObjectuiv.is_loaded();
        if !is_there {
            tracing::info!("the graphics driver cannot tell how long drawing takes");
            return None;
        }
        // SAFETY: the driver has the extension that describes these two functions like this.
        let (query_counter, get_query_object) = unsafe {
            let find = |name| {
                let function = get_proc_address(name);
                (!function.is_null()).then_some(function)
            };
            (
                std::mem::transmute::<*const c_void, QueryCounter>(find("glQueryCounterEXT")?),
                std::mem::transmute::<*const c_void, GetQueryObject>(find(
                    "glGetQueryObjectui64vEXT",
                )?),
            )
        };
        Some(Self {
            query_counter,
            get_query_object,
            waiting: VecDeque::new(),
            unused: Vec::new(),
        })
    }

    /// Have the chip write down the time when it gets here.
    fn ask(&mut self, gl: &Gles2) -> GLuint {
        let query = self.unused.pop().unwrap_or_else(|| {
            let mut query = 0;
            // SAFETY: the context is current, and there is room for one.
            unsafe { gl.GenQueries(1, &mut query) };
            query
        });
        // SAFETY: the context is current, and nothing else uses the query.
        unsafe { (self.query_counter)(query, TIMESTAMP) };
        query
    }

    fn begin(&mut self, gl: &Gles2) -> Option<Begin> {
        self.collect(gl);
        if self.waiting.len() >= MOST_WAITING {
            return None;
        }
        let mut chip = 0;
        // SAFETY: the context is current, and this writes one number.
        unsafe { gl.GetInteger64v(TIMESTAMP, &mut chip) };
        Some(Begin {
            query: self.ask(gl),
            ahead: i128::from(tap_profile::now()) - i128::from(chip),
        })
    }

    fn end(&mut self, gl: &Gles2, name: &'static str, begin: Begin) {
        let end = self.ask(gl);
        // Without this, the chip may only get to it together with the next frame.
        // SAFETY: the context is current.
        unsafe { gl.Flush() };
        self.waiting.push_back(Waiting { name, begin, end });
    }

    /// Note the steps that the chip is done with.
    fn collect(&mut self, gl: &Gles2) {
        let mut disjoint = 0;
        // SAFETY: the context is current, and this writes one number.
        unsafe { gl.GetIntegerv(DISJOINT, &mut disjoint) };
        while let Some(first) = self.waiting.front() {
            let mut is_done = 0;
            // SAFETY: as above, and the query was used.
            unsafe {
                gl.GetQueryObjectuiv(first.end, ffi::QUERY_RESULT_AVAILABLE, &mut is_done);
            }
            if is_done == 0 {
                return;
            }
            let Some(Waiting { name, begin, end }) = self.waiting.pop_front() else {
                return;
            };
            let [from, to] = [begin.query, end].map(|query| {
                let mut chip = 0;
                // SAFETY: as above, and it has the result.
                unsafe { (self.get_query_object)(query, ffi::QUERY_RESULT, &mut chip) };
                self.unused.push(query);
                Time::try_from(i128::from(chip) + begin.ahead).unwrap_or_default()
            });
            // Its clock can start anew, such as after sleep.
            if disjoint == 0 && 0 < from && from <= to {
                tap_profile::add(Track::Graphics, name, from, to);
            }
        }
    }
}
