/* Only built into the Windows laboratory DLL. There is no device fallback. */
#include <freerdp/client/audin.h>
#include <math.h>

typedef struct {
    IAudinDevice base;
    HANDLE stop, thread;
    AUDIO_FORMAT format;
    UINT32 frames;
    AudinReceive receive;
    void* user;
} Tone;

static BOOL tone_supported(IAudinDevice* device, const AUDIO_FORMAT* f) {
    (void)device;
    return f && f->wFormatTag==WAVE_FORMAT_PCM && f->wBitsPerSample==16 &&
           f->nChannels>=1 && f->nChannels<=2 &&
           f->nSamplesPerSec>=8000 && f->nSamplesPerSec<=48000;
}
static UINT tone_set(IAudinDevice* device, const AUDIO_FORMAT* f, UINT32 frames) {
    Tone* t=(Tone*)device;
    if(t->thread || !tone_supported(device,f) || !frames || frames>f->nSamplesPerSec)
        return ERROR_INVALID_PARAMETER;
    t->frames=frames;
    t->format=(AUDIO_FORMAT){0};
    t->format.wFormatTag=WAVE_FORMAT_PCM;
    t->format.wBitsPerSample=16;
    t->format.nChannels=f->nChannels;
    t->format.nSamplesPerSec=f->nSamplesPerSec;
    t->format.nBlockAlign=2*f->nChannels;
    t->format.nAvgBytesPerSec=f->nSamplesPerSec*t->format.nBlockAlign;
    return CHANNEL_RC_OK;
}
static DWORD WINAPI tone_feed(LPVOID arg) {
    Tone* t=(Tone*)arg;
    const size_t bytes=t->frames*t->format.nBlockAlign;
    int16_t* samples=malloc(bytes);
    if(!samples) return ERROR_OUTOFMEMORY;
    const double tau=6.283185307179586;
    const double step=tau*997./t->format.nSamplesPerSec;
    const ULONGLONG start=GetTickCount64();
    ULONGLONG frames=0;
    double phase=0;
    while(1) {
        frames+=t->frames;
        const ULONGLONG due=start+frames*1000/t->format.nSamplesPerSec;
        const ULONGLONG now=GetTickCount64();
        if(WaitForSingleObject(t->stop,due>now?(DWORD)(due-now):0)!=WAIT_TIMEOUT) break;
        int16_t* dst=samples;
        for(UINT32 i=0;i<t->frames;i++) {
            int16_t value=(int16_t)(9000*sin(phase));
            for(UINT16 c=0;c<t->format.nChannels;c++) *dst++=value;
            phase+=step;
            if(phase>=tau) phase-=tau;
        }
        if(t->receive(&t->format,(const BYTE*)samples,bytes,t->user)!=CHANNEL_RC_OK) break;
    }
    free(samples);
    return 0;
}
static UINT tone_open(IAudinDevice* device, AudinReceive receive, void* user) {
    Tone* t=(Tone*)device;
    if(!receive || !t->frames || t->thread) return ERROR_INVALID_PARAMETER;
    ResetEvent(t->stop);
    t->receive=receive;
    t->user=user;
    t->thread=CreateThread(NULL,0,tone_feed,t,0,NULL);
    return t->thread ? CHANNEL_RC_OK : ERROR_INTERNAL_ERROR;
}
static UINT tone_close(IAudinDevice* device) {
    Tone* t=(Tone*)device;
    if(t->thread) {
        SetEvent(t->stop);
        WaitForSingleObject(t->thread,INFINITE);
        CloseHandle(t->thread);
        t->thread=NULL;
    }
    return CHANNEL_RC_OK;
}
static UINT tone_free(IAudinDevice* device) {
    Tone* t=(Tone*)device;
    tone_close(device);
    CloseHandle(t->stop);
    free(t);
    return CHANNEL_RC_OK;
}
static UINT VCAPITYPE tone_entry(PFREERDP_AUDIN_DEVICE_ENTRY_POINTS ep) {
    Tone* t=calloc(1,sizeof(*t));
    if(!t) return ERROR_OUTOFMEMORY;
    t->stop=CreateEventW(NULL,TRUE,FALSE,NULL);
    if(!t->stop) { free(t); return ERROR_INTERNAL_ERROR; }
    t->base.FormatSupported=tone_supported;
    t->base.SetFormat=tone_set;
    t->base.Open=tone_open;
    t->base.Close=tone_close;
    t->base.Free=tone_free;
    UINT rc=ep->pRegisterAudinDevice(ep->plugin,&t->base);
    if(rc!=CHANNEL_RC_OK) tone_free(&t->base);
    return rc;
}
