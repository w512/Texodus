#import <AppKit/AppKit.h>

// Sparkle is only present in the signed app bundle. Keep cargo run and tests
// independent of the framework, and resolve its class after loading the bundle.
@protocol TexodusUpdater
- (BOOL)startUpdater:(NSError **)error;
- (void)checkForUpdates;
@property BOOL automaticallyChecksForUpdates;
@end

@protocol TexodusController
- (instancetype)initWithStartingUpdater:(BOOL)start updaterDelegate:(id)delegate userDriverDelegate:(id)driver;
@property (readonly) id<TexodusUpdater> updater;
@end

static id<TexodusController> controller;
static void (*requestQuit)(void);
static void (^resumeInstall)(void);
static BOOL cancelled;

@interface TexodusUpdateDelegate : NSObject
@end

@implementation TexodusUpdateDelegate
- (BOOL)updaterShouldRelaunchApplication:(id)updater {
    return !cancelled;
}

- (BOOL)updater:(id)updater shouldPostponeRelaunchForUpdate:(id)item
    untilInvokingBlock:(void (^)(void))resume {
    // The Rust side runs the same per-document prompts and profile flush as Cmd-Q.
    resumeInstall = [resume copy];
    requestQuit();
    return YES;
}
@end

static TexodusUpdateDelegate *updateDelegate;

int texodus_update_start(void (*quit)(void)) {
    NSBundle *bundle = NSBundle.mainBundle;
    if (![bundle.bundleURL.pathExtension isEqualToString:@"app"] ||
        ![bundle objectForInfoDictionaryKey:@"SUFeedURL"]) return 0;
    NSURL *url = [bundle.privateFrameworksURL URLByAppendingPathComponent:@"Sparkle.framework"];
    NSError *error = nil;
    if (![[NSBundle bundleWithURL:url] loadAndReturnError:&error]) {
        NSLog(@"Cannot load Sparkle: %@", error);
        return -1;
    }
    requestQuit = quit;
    updateDelegate = [TexodusUpdateDelegate new];
    Class cls = NSClassFromString(@"SPUStandardUpdaterController");
    controller = [(id<TexodusController>)[cls alloc] initWithStartingUpdater:NO
        updaterDelegate:updateDelegate userDriverDelegate:nil];
    if (![controller.updater startUpdater:&error]) {
        NSLog(@"Cannot start Sparkle: %@", error);
        controller = nil;
        return -1;
    }
    return 1;
}

void texodus_update_check(void) {
    [controller.updater checkForUpdates];
}

int texodus_update_automatic(void) {
    return controller.updater.automaticallyChecksForUpdates;
}

void texodus_update_set_automatic(int enabled) {
    controller.updater.automaticallyChecksForUpdates = enabled != 0;
}

void texodus_update_finish(int proceed) {
    if (!resumeInstall) return;
    void (^resume)(void) = resumeInstall;
    resumeInstall = nil;
    // Sparkle checks updaterShouldRelaunchApplication again on continuation.
    cancelled = !proceed;
    resume();
    cancelled = NO;
}
