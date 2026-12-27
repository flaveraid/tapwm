//! Asks PAM, the part of the system that decides about logins, whether a password is right.

use std::{
    error::Error,
    ffi::{c_char, c_int, c_void, CStr, CString},
    ptr,
};

/// The name of our file in `/etc/pam.d`.
pub const SERVICE: &str = "tap-lock";
/// Where systems have such files.
pub const PLACES: [&str; 3] = ["/etc/pam.d", "/usr/lib/pam.d", "/usr/etc/pam.d"];

// From security/_pam_types.h of Linux-PAM.
const SUCCESS: c_int = 0;
const BUFFER_ERROR: c_int = 5;
const CONVERSATION_ERROR: c_int = 19;
const REFRESH_CREDENTIALS: c_int = 0x10;
const PROMPT_HIDDEN: c_int = 1;
const PROMPT_VISIBLE: c_int = 2;

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    text: *mut c_char,
    /// Not used by PAM.
    code: c_int,
}

type Converse = extern "C" fn(
    count: c_int,
    messages: *mut *const Message,
    responses: *mut *mut Response,
    data: *mut c_void,
) -> c_int;

#[repr(C)]
struct Conversation {
    converse: Converse,
    data: *mut c_void,
}

/// Only PAM knows what is in it.
#[repr(C)]
struct Handle {
    _private: [u8; 0],
}

#[link(name = "pam")]
extern "C" {
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        conversation: *const Conversation,
        handle: *mut *mut Handle,
    ) -> c_int;
    fn pam_authenticate(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_acct_mgmt(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_setcred(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_end(handle: *mut Handle, status: c_int) -> c_int;
}

/// What `converse` needs to answer.
struct Answers<'a> {
    password: &'a CStr,
    say: &'a mut dyn FnMut(&str),
}

/// PAM calls this with questions and messages.
#[allow(unsafe_code)]
extern "C" fn converse(
    count: c_int,
    messages: *mut *const Message,
    responses: *mut *mut Response,
    data: *mut c_void,
) -> c_int {
    let Ok(count) = usize::try_from(count) else {
        return CONVERSATION_ERROR;
    };
    if count == 0 || messages.is_null() || responses.is_null() || data.is_null() {
        return CONVERSATION_ERROR;
    }
    // SAFETY: `data` is what `check` gave to PAM, which is still running there, and nothing else
    // uses it meanwhile. Linux-PAM promises `count` pointers to messages. What goes back is
    // allocated with calloc and strdup, because PAM frees it.
    unsafe {
        let free_responses = |list: *mut Response, filled: usize| {
            for index in 0..filled {
                let text = (*list.add(index)).text;
                if !text.is_null() {
                    libc::explicit_bzero(text.cast(), libc::strlen(text));
                    libc::free(text.cast());
                }
            }
            libc::free(list.cast());
        };
        let answers = &mut *data.cast::<Answers>();
        let list = libc::calloc(count, size_of::<Response>()).cast::<Response>();
        if list.is_null() {
            return BUFFER_ERROR;
        }
        for index in 0..count {
            let message = *messages.add(index);
            if message.is_null() {
                free_responses(list, index);
                return CONVERSATION_ERROR;
            }
            let message = &*message;
            match message.style {
                PROMPT_HIDDEN => {
                    let copy = libc::strdup(answers.password.as_ptr());
                    if copy.is_null() {
                        free_responses(list, index);
                        return BUFFER_ERROR;
                    }
                    (*list.add(index)).text = copy;
                }
                // Whatever that is about, it is not the password.
                PROMPT_VISIBLE => {
                    free_responses(list, index);
                    return CONVERSATION_ERROR;
                }
                _ if message.text.is_null() => {}
                _ => (answers.say)(&CStr::from_ptr(message.text).to_string_lossy()),
            }
        }
        *responses = list;
    }
    SUCCESS
}

/// Whether this is the password of the user. This can take seconds. `say` gets what PAM wants to
/// tell them.
#[allow(unsafe_code)]
pub fn check(
    user: &CStr,
    password: &[u8],
    say: &mut dyn FnMut(&str),
) -> Result<bool, Box<dyn Error>> {
    let mut with_end = zeroize::Zeroizing::new(Vec::with_capacity(password.len() + 1));
    with_end.extend(password);
    with_end.push(0);
    let password = CStr::from_bytes_with_nul(&with_end)?;
    let service = CString::new(SERVICE)?;
    let mut answers = Answers { password, say };
    let conversation = Conversation {
        converse,
        data: ptr::from_mut(&mut answers).cast(),
    };
    let mut handle = ptr::null_mut();
    // SAFETY: all of these point to what lives until the end of this function, and PAM is done
    // with it after `pam_end`. The handle is only used if `pam_start` has made it.
    unsafe {
        let status = pam_start(
            service.as_ptr(),
            user.as_ptr(),
            &raw const conversation,
            &raw mut handle,
        );
        if status != SUCCESS || handle.is_null() {
            return Err(format!("PAM does not start (error {status})").into());
        }
        let mut status = pam_authenticate(handle, 0);
        if status == SUCCESS {
            status = pam_acct_mgmt(handle, 0);
        }
        if status == SUCCESS {
            // Tickets for network services, for example, that ran out meanwhile. The password was
            // right even if this fails.
            pam_setcred(handle, REFRESH_CREDENTIALS);
        }
        pam_end(handle, status);
        Ok(status == SUCCESS)
    }
}
