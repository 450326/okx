#import <UIKit/UIKit.h>
#import <math.h>
#import <TargetConditionals.h>

// Use the view's own left edge on both Duo displays. Do not intercept system
// sheets, the scanner or pans that begin inside the trading chart.
typedef void (*BackHandler)(int navigate);
@interface OKXBackGesture : NSObject <UIGestureRecognizerDelegate>
@property(nonatomic, strong) UIScreenEdgePanGestureRecognizer *edge;
@property(nonatomic, assign) BackHandler onBack;
@property(nonatomic, strong) UIView *cover;
- (void)finish:(CGPoint)delta speed:(CGFloat)speed;
@end

@implementation OKXBackGesture
- (void)suspend:(NSNotification *)notification {
    // Cover the last rendered frame before UIKit takes its app switcher snapshot.
    UIView *view = self.edge.view;
    if (view && !self.cover) {
        self.cover = [[UIView alloc] initWithFrame:view.bounds];
        self.cover.backgroundColor = UIColor.systemBackgroundColor;
        self.cover.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
        [view addSubview:self.cover];
    }
    if (self.onBack) self.onBack(0);
}
- (void)attach:(NSNotification *)notification {
    if (UIApplication.sharedApplication.applicationState == UIApplicationStateActive) {
        [self.cover removeFromSuperview];
        self.cover = nil;
    }
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (![scene isKindOfClass:UIWindowScene.class] ||
            scene.activationState != UISceneActivationStateForegroundActive) continue;
        for (UIWindow *window in ((UIWindowScene *)scene).windows) {
            if (!window.isKeyWindow || window.windowLevel != UIWindowLevelNormal ||
                !window.rootViewController) continue;
            if (self.edge.view != window) [window addGestureRecognizer:self.edge];
            return;
        }
    }
}
- (BOOL)gestureRecognizerShouldBegin:(UIGestureRecognizer *)recognizer {
    UIWindow *window = (UIWindow *)recognizer.view;
    CGPoint velocity = [self.edge velocityInView:window];
    return window.isKeyWindow && !window.rootViewController.presentedViewController &&
        velocity.x > fabs(velocity.y);
}
- (void)pan:(UIScreenEdgePanGestureRecognizer *)pan {
    if (pan.state != UIGestureRecognizerStateEnded || !self.onBack) return;
    [self finish:[pan translationInView:pan.view] speed:[pan velocityInView:pan.view].x];
}
- (void)finish:(CGPoint)delta speed:(CGFloat)speed {
    CGFloat threshold = MIN(104, CGRectGetWidth(self.edge.view.bounds) * 0.25);
    if (speed >= 0 && delta.x > fabs(delta.y) &&
        (delta.x >= threshold || (delta.x > 26 && speed > 520))) {
        self.onBack(1);
    }
}
@end

static OKXBackGesture *bridge;
void okx_install_back(BackHandler handler) {
    if (!bridge) {
        bridge = [OKXBackGesture new];
        bridge.edge = [[UIScreenEdgePanGestureRecognizer alloc] initWithTarget:bridge action:@selector(pan:)];
        bridge.edge.edges = UIRectEdgeLeft;
        bridge.edge.delegate = bridge;
        bridge.edge.delaysTouchesBegan = YES;
        [NSNotificationCenter.defaultCenter addObserver:bridge selector:@selector(suspend:)
            name:UIApplicationWillResignActiveNotification object:nil];
        [NSNotificationCenter.defaultCenter addObserver:bridge selector:@selector(suspend:)
            name:UISceneWillDeactivateNotification object:nil];
        for (NSString *name in @[UIWindowDidBecomeKeyNotification, UIApplicationDidBecomeActiveNotification,
                                 UISceneDidActivateNotification]) {
            [NSNotificationCenter.defaultCenter addObserver:bridge selector:@selector(attach:) name:name object:nil];
        }
    }
    bridge.onBack = handler;
    dispatch_async(dispatch_get_main_queue(), ^{ [bridge attach:nil]; });
}

#if TARGET_OS_SIMULATOR
// Simulator bridge test only. It does not synthesize a physical touch.
int okx_probe_edge_back(int complete) {
    UIWindow *window = (UIWindow *)bridge.edge.view;
    if (!window.isKeyWindow || !bridge.edge.enabled || bridge.edge.edges != UIRectEdgeLeft ||
        !bridge.onBack || ![window.gestureRecognizers containsObject:bridge.edge]) return 0;
    [bridge finish:complete ? CGPointMake(160, 4) : CGPointMake(9, 2) speed:10];
    return 1;
}
#endif
