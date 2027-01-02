// eris_ios_main.m - entry bridge for `eris build --target ios-ipa`.
//
// An iOS app needs a `main` that calls UIApplicationMain, while an
// ErisScript program also defines `main`. The packaging flow therefore
// renames the program entry to `eris_program_main` (llvm-objcopy
// --redefine-sym) before archiving it into liberis_app.a, and this file
// provides the real executable entry: it starts UIKit, then runs the
// ErisScript program on a background thread and shows a plain view.
// App frameworks (eriten / wgpui-kit) replace this view layer with their
// own Metal view as they adopt the target.

#import <UIKit/UIKit.h>

extern int eris_program_main(int argc, char **argv);

@interface ErisAppDelegate : UIResponder <UIApplicationDelegate>
@property (strong, nonatomic) UIWindow *window;
@end

@implementation ErisAppDelegate

- (BOOL)application:(UIApplication *)application
    didFinishLaunchingWithOptions:(NSDictionary *)launchOptions {
    (void)application;
    (void)launchOptions;
    self.window = [[UIWindow alloc] initWithFrame:[[UIScreen mainScreen] bounds]];
    UIViewController *root = [[UIViewController alloc] init];
    root.view = [[UIView alloc] initWithFrame:[[UIScreen mainScreen] bounds]];
    root.view.backgroundColor = [UIColor blackColor];
    self.window.rootViewController = root;
    [self.window makeKeyAndVisible];

    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        char arg0[] = "eris_app";
        char *argv[2];
        argv[0] = arg0;
        argv[1] = NULL;
        (void)eris_program_main(1, argv);
    });
    return YES;
}

@end

int main(int argc, char **argv) {
    @autoreleasepool {
        return UIApplicationMain(argc, argv, nil,
                                 NSStringFromClass([ErisAppDelegate class]));
    }
}
