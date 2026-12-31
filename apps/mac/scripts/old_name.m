// Takes back the reminders that Quire gave to macOS until 27.2, when it was known as app.quire.Quire. Only what
// has that name can, and macOS would show each of them a second time beside the one of Quire as it is now.
// bundle.sh makes a small app of it, which Quire runs once: see src/old_name.rs.
#import <CoreServices/CoreServices.h>
#import <UserNotifications/UserNotifications.h>

int main(void) {
  @autoreleasepool {
    // Nobody waits for it for longer.
    alarm(10);
    // macOS only answers an app that it knows the place of.
    LSRegisterURL((__bridge CFURLRef)NSBundle.mainBundle.bundleURL, true);
    UNUserNotificationCenter *center = UNUserNotificationCenter.currentNotificationCenter;
    [center removeAllPendingNotificationRequests];
    // It is done with that by the time that it answers.
    dispatch_semaphore_t answered = dispatch_semaphore_create(0);
    __block NSUInteger left = 1;
    [center getPendingNotificationRequestsWithCompletionHandler:^(NSArray<UNNotificationRequest *> *requests) {
      left = requests.count;
      dispatch_semaphore_signal(answered);
    }];
    dispatch_semaphore_wait(answered, DISPATCH_TIME_FOREVER);
    return left > 0;
  }
}
