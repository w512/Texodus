// Test host for the same bridge and framework embedded in Texodus.
#import <Sparkle/Sparkle.h>
#import "../crates/texodus-native/src/updater.m"

// Only this temporary host accepts the local test update without user input.
@interface TestDriver : SPUStandardUserDriver
@end
@implementation TestDriver
- (void)showUpdateFoundWithAppcastItem:(SUAppcastItem *)item state:(SPUUserUpdateState *)state reply:(void (^)(SPUUserUpdateChoice))reply {
    reply(SPUUserUpdateChoiceInstall);
}
- (void)showReadyToInstallAndRelaunch:(void (^)(SPUUserUpdateChoice))reply {
    reply(SPUUserUpdateChoiceInstall);
}
- (void)showUpdaterError:(NSError *)error acknowledgement:(void (^)(void))ack {
    NSLog(@"Install failed: %@", error);
    exit(7);
}
@end

static void install(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        texodus_update_finish(1);
    });
}

static int requests;
static void request(void) { ++requests; }
static NSString *result;

@interface TexodusUpdateDelegate (Probe)
@end

@implementation TexodusUpdateDelegate (Probe)
- (void)updater:(id)updater didFindValidUpdate:(id)item {
    result = [@"available:" stringByAppendingString:[item valueForKey:@"versionString"]];
}
- (void)updaterDidNotFindUpdate:(id)updater error:(NSError *)error {
    result = @"current";
}
- (void)updater:(id)updater didAbortWithError:(NSError *)error {
    if (error.code != 1001) NSLog(@"Sparkle rejected check: %@", error);
    if (!result) result = [NSString stringWithFormat:@"error:%ld", (long)error.code];
}
@end

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp finishLaunching];
        NSBundle *bundle = NSBundle.mainBundle;
        if (![bundle.bundleIdentifier hasPrefix:@"dev.texodus.probe."]) return 1;
        if ([bundle objectForInfoDictionaryKey:@"ProbeInstalled"]) {
            NSURL *marker = [[bundle.bundleURL URLByDeletingLastPathComponent] URLByAppendingPathComponent:@"restarted"];
            return [@"ok" writeToURL:marker atomically:YES encoding:NSUTF8StringEncoding error:NULL] ? 0 : 8;
        }
        if (getenv("TEXODUS_TEST_INSTALL")) {
            requestQuit = install;
            updateDelegate = [TexodusUpdateDelegate new];
            TestDriver *driver = [[TestDriver alloc] initWithHostBundle:bundle delegate:nil];
            SPUUpdater *updater = [[SPUUpdater alloc] initWithHostBundle:bundle applicationBundle:bundle
                userDriver:driver delegate:(id<SPUUpdaterDelegate>)updateDelegate];
            if (![updater startUpdater:NULL]) return 9;
            [updater checkForUpdates];
            [NSApp run];
            return 0;
        }
        if (texodus_update_start(request) != 1) return 2;
        for (int accept = 0; accept <= 1; ++accept) {
            __block int allowed = -1;
            if (![updateDelegate updater:nil shouldPostponeRelaunchForUpdate:nil
                untilInvokingBlock:^{
                    allowed = [updateDelegate updaterShouldRelaunchApplication:nil];
                }]) return 3;
            if (allowed != -1 || requests != accept + 1) return 4;
            texodus_update_finish(accept);
            if (allowed != accept) return 5;
        }
        [(NSObject *)controller.updater performSelector:@selector(checkForUpdateInformation)];
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:15];
        while (!result && deadline.timeIntervalSinceNow > 0) {
            [[NSRunLoop mainRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
        }
        if (!result) return 6;
        puts(result.UTF8String);
        return 0;
    }
}
