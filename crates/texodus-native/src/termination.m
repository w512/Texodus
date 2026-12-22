#import <AppKit/AppKit.h>
#import <objc/runtime.h>

// Quit from the Dock, logout and shutdown arrive as an Apple event and would
// otherwise end the process without the prompts for unsaved documents.
static void (*requestQuit)(void);
static BOOL pending;

static NSApplicationTerminateReply shouldTerminate(id __unused self, SEL __unused command,
    NSApplication * __unused app) {
    NSAppleEventDescriptor *event = NSAppleEventManager.sharedAppleEventManager.currentAppleEvent;
    // The app calls terminate: itself only after all windows have agreed to close.
    // That call comes from the main queue, which could not run tasks while waiting.
    if (event.eventClass != kCoreEventClass || event.eventID != kAEQuitApplication)
        return NSTerminateNow;
    pending = YES;
    requestQuit();
    return NSTerminateLater;
}

// GPUI owns the application delegate and has no hook for this decision.
int texodus_termination_install(void (*quit)(void)) {
    requestQuit = quit;
    return class_addMethod([NSApp.delegate class], @selector(applicationShouldTerminate:),
        (IMP)shouldTerminate, "Q@:@");
}

int texodus_termination_reply(int proceed) {
    if (!pending) return 0;
    pending = NO;
    // The reply may run shutdown handlers, so leave the current GPUI update first.
    dispatch_async(dispatch_get_main_queue(), ^{
        [NSApp replyToApplicationShouldTerminate:proceed != 0];
    });
    return 1;
}
