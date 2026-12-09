/**
 * CasaTune mail: email and Google Calendar invites sent from this Google
 * account, so the CasaTune server needs no mail password.
 *
 * The server POSTs JSON here with a shared secret. Google sometimes stalls a
 * request from a server, so the server retries with the same requestId; a
 * request already done returns its first answer instead of running again.
 * Actions:
 *   ping        -> { ok, quota }                       (setup check)
 *   email       { to, subject, text, replyTo? }        -> { ok }
 *   createEvent { title, description, link, start, end, guests[] } -> { ok, eventId, meet? }
 *   cancelEvent { eventId }                            -> { ok }
 *
 * Setup steps: deploy/apps-script/README.md
 */

var SECRET_PROPERTY = 'CASATUNE_SECRET';
var MAX_GUESTS = 60;
var REPEAT_WINDOW_SECONDS = 600;

function doPost(e) {
  try {
    var req = JSON.parse((e && e.postData && e.postData.contents) || '{}');
    var secret = PropertiesService.getScriptProperties().getProperty(SECRET_PROPERTY);
    if (!secret || secret.length < 24) {
      return reply_({ ok: false, error: 'Set ' + SECRET_PROPERTY + ' (24+ characters) in Project Settings > Script properties.' });
    }
    if (!safeEqual_(String(req.secret || ''), secret)) {
      return reply_({ ok: false, error: 'unauthorized' });
    }
    if (req.action === 'ping') {
      return reply_({ ok: true, quota: MailApp.getRemainingDailyQuota(), cancelNotices: hasCalendarService_() });
    }
    return reply_(once_(req, function () { return run_(req); }));
  } catch (err) {
    return reply_({ ok: false, error: String((err && err.message) || err) });
  }
}

function run_(req) {
  switch (req.action) {
    case 'email':
      return sendEmail_(req);
    case 'createEvent':
      return createEvent_(req);
    case 'cancelEvent':
      return cancelEvent_(req);
    default:
      return { ok: false, error: 'unknown action' };
  }
}

// Runs `work` once per requestId: a retry of a request that already ran (or
// is still running) gets the first answer, so nobody is invited twice.
function once_(req, work) {
  var id = typeof req.requestId === 'string' ? req.requestId.slice(0, 200) : '';
  if (!id) return work();
  var cache = CacheService.getScriptCache();
  var key = 'req:' + id;
  var lock = LockService.getScriptLock();
  if (!lock.tryLock(25000)) return { ok: false, error: 'busy, try again' };
  try {
    var done = cache.get(key);
    if (done) return JSON.parse(done);
    var result = work();
    // Only remember successes: a failure should be tried again for real.
    if (result && result.ok) cache.put(key, JSON.stringify(result), REPEAT_WINDOW_SECONDS);
    return result;
  } finally {
    lock.releaseLock();
  }
}

// Opening the web app's address in a browser shows only this.
function doGet() {
  return reply_({ ok: true });
}

function sendEmail_(req) {
  var to = String(req.to || '').trim();
  if (!isEmail_(to)) return { ok: false, error: 'invalid recipient' };
  var options = {
    to: to,
    subject: clip_(req.subject, 250),
    body: clip_(req.text, 20000),
    name: 'CasaTune',
  };
  if (isEmail_(req.replyTo)) options.replyTo = req.replyTo;
  MailApp.sendEmail(options);
  return { ok: true };
}

function createEvent_(req) {
  var start = new Date(req.start);
  var end = new Date(req.end);
  if (isNaN(start.getTime()) || isNaN(end.getTime()) || end <= start) {
    return { ok: false, error: 'invalid start or end time' };
  }
  var guests = (req.guests || []).map(function (g) { return String(g).trim(); }).filter(isEmail_);
  if (guests.length > MAX_GUESTS) return { ok: false, error: 'too many guests' };
  if (hasCalendarService_()) return createEventNoMeet_(req, start, end, guests);
  // Without the Calendar service, Google adds a Meet link if this account's
  // Calendar setting "Automatically add Google Meet" is on.
  var event = CalendarApp.getDefaultCalendar().createEvent(clip_(req.title, 200), start, end, {
    description: clip_(req.description, 8000),
    location: clip_(req.link, 500),
    guests: guests.join(','),
    sendInvites: true,
  });
  // The invites are already sent: a failure here must not report an error,
  // or the server would retry and invite everyone again.
  try {
    event.setGuestsCanSeeGuests(false);
    event.setGuestsCanInviteOthers(false);
  } catch (err) {
    console.warn('Could not hide the guest list: ' + err);
  }
  return { ok: true, eventId: event.getId() };
}

// Sessions happen in CasaTune, not Google Meet. Google may add a Meet link to
// every new event (a Calendar setting), so make the event without guests,
// take any Meet link off, and only then invite the guests.
function createEventNoMeet_(req, start, end, guests) {
  var ev = Calendar.Events.insert({
    summary: clip_(req.title, 200),
    description: clip_(req.description, 8000),
    location: clip_(req.link, 500),
    start: { dateTime: start.toISOString() },
    end: { dateTime: end.toISOString() },
    guestsCanSeeOtherGuests: false,
    guestsCanInviteOthers: false,
  }, 'primary', { sendUpdates: 'none', conferenceDataVersion: 1 });
  try {
    if (ev.conferenceData) {
      ev = Calendar.Events.patch({ conferenceData: null }, 'primary', ev.id, { sendUpdates: 'none', conferenceDataVersion: 1 });
    }
    if (guests.length) {
      ev = Calendar.Events.patch({
        attendees: guests.map(function (g) { return { email: g }; }),
      }, 'primary', ev.id, { sendUpdates: 'all', conferenceDataVersion: 1 });
    }
  } catch (err) {
    // Nobody was invited yet: remove the half-made event so a retry starts clean.
    try { Calendar.Events.remove('primary', ev.id, { sendUpdates: 'none' }); } catch (ignored) {}
    throw err;
  }
  // iCalUID ("…@google.com") is the id CalendarApp.getEventById takes.
  return { ok: true, eventId: ev.iCalUID, meet: !!ev.conferenceData };
}

function cancelEvent_(req) {
  var id = String(req.eventId || '');
  if (!id) return { ok: false, error: 'missing eventId' };
  var calendar = CalendarApp.getDefaultCalendar();
  var event = calendar.getEventById(id);
  if (!event) return { ok: true, missing: true };
  if (hasCalendarService_()) {
    // The Calendar API can tell every guest it's cancelled.
    Calendar.Events.remove('primary', id.replace(/@google\.com$/, ''), { sendUpdates: 'all' });
    return { ok: true };
  }
  // Without the Calendar service, delete it and tell the guests ourselves.
  var guests = event.getGuestList().map(function (g) { return g.getEmail(); }).filter(isEmail_);
  var title = event.getTitle();
  var when = Utilities.formatDate(event.getStartTime(), calendar.getTimeZone(), "EEEE d MMMM yyyy, HH:mm z");
  event.deleteEvent();
  guests.forEach(function (to) {
    MailApp.sendEmail({
      to: to,
      subject: 'Cancelled: “' + title + '”',
      body: 'The CasaTune session “' + title + '” on ' + when + ' has been cancelled.\n',
      name: 'CasaTune',
    });
  });
  return { ok: true };
}

function hasCalendarService_() {
  return typeof Calendar !== 'undefined' && !!Calendar.Events;
}

function reply_(obj) {
  return ContentService.createTextOutput(JSON.stringify(obj)).setMimeType(ContentService.MimeType.JSON);
}

function isEmail_(s) {
  return typeof s === 'string' && /^[^\s@,;<>]+@[^\s@,;<>]+\.[^\s@,;<>]+$/.test(s);
}

function clip_(s, max) {
  return String(s == null ? '' : s).slice(0, max);
}

// Same time whatever the input, so the secret can't be guessed piece by piece.
function safeEqual_(a, b) {
  var diff = a.length ^ b.length;
  for (var i = 0; i < b.length; i++) {
    diff |= (a.charCodeAt(i) || 0) ^ b.charCodeAt(i);
  }
  return diff === 0;
}

/** Run once from the editor (Run > setup) to grant permissions and see your daily email quota. */
function setup() {
  var secret = PropertiesService.getScriptProperties().getProperty(SECRET_PROPERTY);
  Logger.log('Secret set: %s', !!secret && secret.length >= 24);
  Logger.log('Emails left today: %s', MailApp.getRemainingDailyQuota());
  Logger.log('Calendar: %s', CalendarApp.getDefaultCalendar().getName());
  Logger.log('Calendar service (no Meet links, cancellation notices): %s', hasCalendarService_());
}
