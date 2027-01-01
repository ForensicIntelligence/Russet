#import <Foundation/Foundation.h>
#import <AVFoundation/AVFoundation.h>
#import <Speech/Speech.h>

typedef void (*RussetVoiceCallback)(const char *transcript, const char *status, int is_listening);

static AVAudioEngine *gEngine = nil;
static SFSpeechAudioBufferRecognitionRequest *gRequest = nil;
static SFSpeechRecognitionTask *gTask = nil;
static SFSpeechRecognizer *gRecognizer = nil;
static RussetVoiceCallback gCallback = NULL;
static BOOL gListening = NO;

static void notify_rust(NSString *transcript, NSString *status, BOOL listening) {
    if (gCallback == NULL) return;
    const char *t = transcript ? [transcript UTF8String] : "";
    const char *s = status ? [status UTF8String] : "";
    gCallback(t, s, listening ? 1 : 0);
}

void russet_voice_stop(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (gTask) {
            [gTask cancel];
            gTask = nil;
        }
        if (gRequest) {
            [gRequest endAudio];
            gRequest = nil;
        }
        if (gEngine) {
            if (gEngine.isRunning) {
                [gEngine stop];
            }
            [gEngine.inputNode removeTapOnBus:0];
            gEngine = nil;
        }
        gListening = NO;
        notify_rust(nil, @"", NO);
    });
}

static void begin_live_recognition(void) {
    if (gTask) { [gTask cancel]; gTask = nil; }
    if (gRequest) { [gRequest endAudio]; gRequest = nil; }
    if (gEngine) {
        if (gEngine.isRunning) [gEngine stop];
        [gEngine.inputNode removeTapOnBus:0];
        gEngine = nil;
    }

    SFSpeechRecognizer *rec = [[SFSpeechRecognizer alloc] initWithLocale:[NSLocale currentLocale]];
    if (!rec || !rec.isAvailable) {
        gListening = NO;
        notify_rust(nil, @"On-device Speech Recognizer is currently unavailable.", NO);
        return;
    }
    gRecognizer = rec;

    SFSpeechAudioBufferRecognitionRequest *req = [[SFSpeechAudioBufferRecognitionRequest alloc] init];
    req.shouldReportPartialResults = YES;
    if (@available(macOS 10.15, *)) {
        if (rec.supportsOnDeviceRecognition) {
            req.requiresOnDeviceRecognition = YES;
        }
    }
    gRequest = req;

    AVAudioEngine *engine = [[AVAudioEngine alloc] init];
    AVAudioInputNode *inputNode = engine.inputNode;
    AVAudioFormat *format = [inputNode outputFormatForBus:0];
    if (format.channelCount == 0 || format.sampleRate <= 0) {
        gListening = NO;
        notify_rust(nil, @"No active microphone input device detected.", NO);
        return;
    }

    [inputNode installTapOnBus:0 bufferSize:1024 format:format block:^(AVAudioPCMBuffer *buffer, AVAudioTime *when) {
        (void)when;
        [req appendAudioPCMBuffer:buffer];
    }];

    [engine prepare];
    NSError *err = nil;
    if (![engine startAndReturnError:&err]) {
        gListening = NO;
        NSString *msg = [NSString stringWithFormat:@"Audio engine failed: %@", err.localizedDescription ?: @"unknown error"];
        notify_rust(nil, msg, NO);
        return;
    }

    gEngine = engine;
    gListening = YES;
    notify_rust(nil, @"Listening… speak your workflow (say \"run workflow\" to apply, \"stop listening\" to end).", YES);

    gTask = [rec recognitionTaskWithRequest:req resultHandler:^(SFSpeechRecognitionResult *result, NSError *error) {
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!gListening) return;
            if (result && result.bestTranscription.formattedString.length > 0) {
                notify_rust(result.bestTranscription.formattedString,
                            @"Listening… speak your workflow (say \"run workflow\" to apply, \"stop listening\" to end).",
                            YES);
            }
            if (error || (result && result.isFinal)) {
                if (error && gListening) {
                    notify_rust(nil, [NSString stringWithFormat:@"Voice stopped: %@", error.localizedDescription], NO);
                }
                russet_voice_stop();
            }
        });
    }];
}

// STRICT PRIVACY INVARIANT: Only called when the user explicitly clicks the Voice Microphone button.
void russet_voice_start(RussetVoiceCallback cb) {
    gCallback = cb;
    dispatch_async(dispatch_get_main_queue(), ^{
        notify_rust(nil, @"Requesting Speech & Microphone permission…", NO);
        [SFSpeechRecognizer requestAuthorization:^(SFSpeechRecognizerAuthorizationStatus status) {
            dispatch_async(dispatch_get_main_queue(), ^{
                if (status != SFSpeechRecognizerAuthorizationStatusAuthorized) {
                    gListening = NO;
                    notify_rust(nil, @"Speech Recognition permission denied. Enable Russet in System Settings > Privacy & Security.", NO);
                    return;
                }
                [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) {
                    dispatch_async(dispatch_get_main_queue(), ^{
                        if (!granted) {
                            gListening = NO;
                            notify_rust(nil, @"Microphone permission denied. Enable Russet in System Settings > Privacy & Security > Microphone.", NO);
                            return;
                        }
                        begin_live_recognition();
                    });
                }];
            });
        }];
    });
}
