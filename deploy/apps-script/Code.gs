/**
 * CasaTune mail: email and Google Calendar invites sent from this Google
 * account, so the CasaTune server needs no mail password.
 *
 * The server POSTs JSON here with a shared secret. Actions:
 *   ping        -> { ok, quota }                       (setup check)
 *   email       { to, subject, text, replyTo? }        -> { ok }
 *   createEvent { title, description, link, start, end, guests[] } -> { ok, eventId }
 *   cancelEvent { eventId }                            -> { ok }
 *
 * Setup steps: deploy/apps-script/README.md
 */

var SECRET_PROPERTY = 'CASATUNE_SECRET';
var MAX_GUESTS = 60;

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
    switch (req.action) {
      case 'ping':
        return reply_({ ok: true, quota: MailApp.getRemainingDailyQuota(), cancelNotices: hasCalendarService_() });
      case 'email':
        return reply_(sendEmail_(req));
      case 'createEvent':
        return reply_(createEvent_(req));
      case 'cancelEvent':
        return reply_(cancelEvent_(req));
      default:
        return reply_({ ok: false, error: 'unknown action' });
    }
  } catch (err) {
    return reply_({ ok: false, error: String((err && err.message) || err) });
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
  var event = CalendarApp.getDefaultCalendar().createEvent(clip_(req.title, 200), start, end, {
    description: clip_(req.description, 8000),
    location: clip_(req.link, 500),
    guests: guests.join(','),
    sendInvites: true,
  });
  event.setGuestsCanSeeOtherGuests(false);
  event.setGuestsCanInviteOthers(false);
  return { ok: true, eventId: event.getId() };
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
  Logger.log('Cancellation notices via Calendar service: %s', hasCalendarService_());
}
