#import <UIKit/UIKit.h>
#import <AVFoundation/AVFoundation.h>

// Slint 1.19 attaches the window through scene notifications. Accept only live
// redirects here. Cold launches have no pending encrypted session to resume.
static NSData *walletResponse;
@interface OKXWalletSceneDelegate : NSObject <UIWindowSceneDelegate>
@end
@implementation OKXWalletSceneDelegate
- (void)scene:(UIScene *)scene openURLContexts:(NSSet<UIOpenURLContext *> *)contexts {
    for (UIOpenURLContext *context in contexts) {
        NSURL *url = context.URL;
        if (![url.scheme isEqualToString:@"okxaiagent"] || ![url.host isEqualToString:@"wallet"]) continue;
        NSData *data = [url.absoluteString dataUsingEncoding:NSUTF8StringEncoding];
        if (data.length && data.length < 12288) walletResponse = data;
    }
}
@end
int okx_wallet_take(unsigned char *dst, int max) {
    NSData *data = walletResponse;
    walletResponse = nil;
    if (!data.length || data.length > (NSUInteger)max) return 0;
    [data getBytes:dst length:data.length];
    return (int)data.length;
}

// All UI state and the Rust polling entry points live on the main thread.
@interface OKXPairScanner : UIViewController <AVCaptureMetadataOutputObjectsDelegate>
@property(nonatomic,strong) AVCaptureSession *session;
@property(nonatomic,strong) AVCaptureVideoPreviewLayer *preview;
@property(nonatomic,strong) dispatch_queue_t cameraQueue;
@property(nonatomic,strong) NSData *payload;
@property(nonatomic) int status;
@property(nonatomic) BOOL finished;
@end
static OKXPairScanner *active;

@implementation OKXPairScanner
- (void)finish:(int)status {
    if (_finished) return;
    _finished = YES;
    _status = status;
    [[NSNotificationCenter defaultCenter] removeObserver:self];
    AVCaptureSession *session = _session;
    if (session) dispatch_async(_cameraQueue, ^{ [session stopRunning]; });
    if (self.presentingViewController) [self dismissViewControllerAnimated:NO completion:nil];
}
- (void)cancel { [self finish:1]; }
- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.blackColor;
    UILabel *label = [UILabel new];
    label.text = @"将另一台设备的二维码放入画面";
    label.textColor = UIColor.whiteColor;
    label.backgroundColor = [UIColor colorWithWhite:0 alpha:0.65];
    label.textAlignment = NSTextAlignmentCenter;
    UIButton *button = [UIButton buttonWithType:UIButtonTypeSystem];
    [button setTitle:@"取消扫码" forState:UIControlStateNormal];
    [button setTitleColor:UIColor.whiteColor forState:UIControlStateNormal];
    button.backgroundColor = [UIColor colorWithWhite:0.15 alpha:0.9];
    button.layer.cornerRadius = 12;
    [button addTarget:self action:@selector(cancel) forControlEvents:UIControlEventTouchUpInside];
    for (UIView *v in @[label,button]) {
        v.translatesAutoresizingMaskIntoConstraints = NO;
        [self.view addSubview:v];
    }
    UILayoutGuide *safe = self.view.safeAreaLayoutGuide;
    [NSLayoutConstraint activateConstraints:@[
        [label.topAnchor constraintEqualToAnchor:safe.topAnchor constant:12],
        [label.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor],
        [label.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor],
        [label.heightAnchor constraintEqualToConstant:46],
        [button.centerXAnchor constraintEqualToAnchor:safe.centerXAnchor],
        [button.bottomAnchor constraintEqualToAnchor:safe.bottomAnchor constant:-20],
        [button.widthAnchor constraintEqualToConstant:160],
        [button.heightAnchor constraintEqualToConstant:48]
    ]];
    [[NSNotificationCenter defaultCenter] addObserver:self selector:@selector(background:) name:UIApplicationDidEnterBackgroundNotification object:nil];
}
- (void)background:(NSNotification *)note { [self cancel]; }
- (void)startCamera {
    if (self != active || self.finished) return;
    AVCaptureDevice *device = [AVCaptureDevice defaultDeviceWithMediaType:AVMediaTypeVideo];
    AVCaptureDeviceInput *input = device ? [AVCaptureDeviceInput deviceInputWithDevice:device error:NULL] : nil;
    AVCaptureMetadataOutput *output = [AVCaptureMetadataOutput new];
    AVCaptureSession *session = [AVCaptureSession new];
    if (!input || ![session canAddInput:input]) { [self finish:3]; return; }
    [session addInput:input];
    if (![session canAddOutput:output]) { [self finish:3]; return; }
    [session addOutput:output];
    if (![output.availableMetadataObjectTypes containsObject:AVMetadataObjectTypeQRCode]) { [self finish:3]; return; }
    [output setMetadataObjectsDelegate:self queue:dispatch_get_main_queue()];
    output.metadataObjectTypes = @[AVMetadataObjectTypeQRCode];
    self.session = session;
    self.cameraQueue = dispatch_queue_create("okx.scan", DISPATCH_QUEUE_SERIAL);
    self.preview = [AVCaptureVideoPreviewLayer layerWithSession:session];
    self.preview.videoGravity = AVLayerVideoGravityResizeAspectFill;
    [self.view.layer insertSublayer:self.preview atIndex:0];
    [self.view setNeedsLayout];
    dispatch_async(self.cameraQueue, ^{ [session startRunning]; });
}
- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    self.preview.frame = self.view.bounds;
    UIInterfaceOrientation orientation = self.view.window.windowScene.interfaceOrientation;
    if (orientation != UIInterfaceOrientationUnknown && self.preview.connection.isVideoOrientationSupported)
        self.preview.connection.videoOrientation = (AVCaptureVideoOrientation)orientation;
}
- (void)captureOutput:(AVCaptureOutput *)output didOutputMetadataObjects:(NSArray<__kindof AVMetadataObject *> *)objects fromConnection:(AVCaptureConnection *)connection {
    if (self != active || self.finished) return;
    for (AVMetadataMachineReadableCodeObject *code in objects) {
        NSString *text = code.stringValue;
        if (!text.length) continue;
        self.payload = text.length <= 96 ? [text dataUsingEncoding:NSUTF8StringEncoding] : nil;
        [self finish:self.payload.length ? 0 : 3];
        return;
    }
}
@end

void okx_scan_cancel(void) {
    [active cancel];
    active = nil;
}
void okx_scan_begin(void) {
    okx_scan_cancel();
    active = [OKXPairScanner new];
    // Keep the Slint presenter attached while the scanner is open.
    active.modalPresentationStyle = UIModalPresentationOverFullScreen;
    UIViewController *root = nil;
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (![scene isKindOfClass:UIWindowScene.class] || scene.activationState != UISceneActivationStateForegroundActive) continue;
        for (UIWindow *window in ((UIWindowScene *)scene).windows) {
            if (window.hidden || !window.rootViewController || window.windowLevel != UIWindowLevelNormal) continue;
            if (!root || window.isKeyWindow) root = window.rootViewController;
            if (window.isKeyWindow) break;
        }
        if (root) break;
    }
    while (root.presentedViewController) root = root.presentedViewController;
    if (!root.viewIfLoaded.window || root.isBeingDismissed) { [active finish:3]; return; }
    OKXPairScanner *scanner = active;
    [root presentViewController:scanner animated:NO completion:^{
        if (scanner != active || scanner.finished) return;
        [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL granted) {
            dispatch_async(dispatch_get_main_queue(), ^{
                if (scanner != active || scanner.finished) return;
                if (granted) [scanner startCamera]; else [scanner finish:2];
            });
        }];
    }];
}
int okx_scan_read(unsigned char *out, int capacity) {
    if (!active || !active.finished) return 0;
    if (active.status) return -active.status;
    NSData *data = active.payload;
    if (!data.length || data.length > (NSUInteger)capacity) return -3;
    [data getBytes:out length:data.length];
    return (int)data.length;
}
void okx_open_external(const char *raw) {
    if (!raw) return;
    NSString *value = [NSString stringWithUTF8String:raw];
    NSURL *url = value ? [NSURL URLWithString:value] : nil;
    if (!url || ![url.scheme isEqualToString:@"https"]) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        [UIApplication.sharedApplication openURL:url options:@{} completionHandler:nil];
    });
}

// Invoked on the Slint main thread. The user chooses Files or a signing app.
int okx_share_update(const char *raw) {
    if (!raw || !NSThread.isMainThread) return 0;
    NSString *path = [NSString stringWithUTF8String:raw];
    if (![path.pathExtension isEqualToString:@"ipa"] || ![NSFileManager.defaultManager fileExistsAtPath:path]) return 0;
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (![scene isKindOfClass:UIWindowScene.class] || scene.activationState != UISceneActivationStateForegroundActive) continue;
        for (UIWindow *window in ((UIWindowScene *)scene).windows) {
            UIViewController *root = window.rootViewController;
            if (!window.isKeyWindow || !root || root.presentedViewController) continue;
            UIActivityViewController *sheet = [[UIActivityViewController alloc]
                initWithActivityItems:@[[NSURL fileURLWithPath:path]] applicationActivities:nil];
            sheet.popoverPresentationController.sourceView = root.view;
            sheet.popoverPresentationController.sourceRect = CGRectMake(CGRectGetMidX(root.view.bounds), CGRectGetMidY(root.view.bounds), 1, 1);
            [root presentViewController:sheet animated:YES completion:nil];
            return 1;
        }
    }
    return 0;
}
