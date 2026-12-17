// The next round half-hour.
const nextHalfHour = (): Date => {
  const date = new Date();
  date.setMinutes(date.getMinutes() + 30 - (date.getMinutes() % 30), 0, 0);
  return date;
};

/** Default time for something new on the calendar: 10 AM on a future day,
 *  the next half-hour today or when no day was picked. */
export const defaultStartOn = (day?: Date): Date => {
  if (!day || day.toDateString() === new Date().toDateString()) {
    return nextHalfHour();
  }
  const start = new Date(day);
  start.setHours(10, 0, 0, 0);
  return start;
};
