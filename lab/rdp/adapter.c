/* Synchronous desktop and probe ABIs. Probe input is restricted to loopback. */
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#endif
#include <freerdp/client.h>
#include <freerdp/transport_io.h>
#include <freerdp/addin.h>
#include <freerdp/client/channels.h>
#include <freerdp/client/cmdline.h>
#include <freerdp/client/rdpsnd.h>
#include <freerdp/config.h>
#include <freerdp/error.h>
#include <freerdp/codec/h264.h>
#include <stdint.h>
#include <string.h>
#include <freerdp/client/disp.h>
#include <freerdp/client/cliprdr.h>
#include <openssl/crypto.h>
#include <freerdp/gdi/gdi.h>
#include <freerdp/graphics.h>
#include <freerdp/codec/color.h>
#include <stdlib.h>
#include <freerdp/event.h>
#include <freerdp/settings.h>
#include <winpr/synch.h>
#include <winpr/sysinfo.h>
#include <winpr/wlog.h>
#include <openssl/pem.h>
#include <openssl/x509.h>
#include <limits.h>
#include <string.h>

#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif

typedef int (*sample_fn)(void*, unsigned, unsigned, unsigned, unsigned, int);
typedef int (*verify_fn)(void*, const unsigned char*);
typedef int (*frame_fn)(void*, const unsigned char*, unsigned, unsigned, unsigned,
                        unsigned, unsigned, unsigned, unsigned);
typedef int (*next_input_fn)(void*, unsigned short*);
typedef void (*cursor_fn)(void*, int);
typedef void (*shape_fn)(void*, const BYTE*, unsigned, unsigned, unsigned, unsigned);
typedef unsigned (*clipboard_fn)(void*, int, BYTE*, unsigned);
/* v8: fixed-width metadata only. Events 2/3 borrow input, 4/5 fill output. */
typedef struct { UINT32 format,stream,index,flags,low,high,count; } ClipPacket;
typedef UINT (*exchange_fn)(void*,UINT,ClipPacket*,BYTE*,UINT);
typedef UINT (*audio_fn)(void*, UINT, UINT, const BYTE*, size_t);
/* v16: NULL data queries format support. A wave returns playback delay in ms.
 * The descriptor and its extra data are borrowed only for the callback. */
typedef UINT (*encoded_fn)(void*,const AUDIO_FORMAT*,const BYTE*,size_t);
typedef struct {
    rdpClientContext common;
    audio_fn audio;
    encoded_fn encoded;
    const unsigned char* pin;
    void* state;
    sample_fn sample;
    frame_fn frame;
    verify_fn verify;
    verify_fn gateway_verify;
    int (*socket_once)(void*);
    cursor_fn cursor;
    shape_fn shape;
    DispClientContext* display;
    CliprdrClientContext* clip;
    clipboard_fn clipboard;
    exchange_fn exchange;
    BOOL stream_files;
    CRITICAL_SECTION guard;
    int request, ready, finish, rejected, keys;
    UINT32 max_displays;
} Probe;

/* Route both RDPSND transports to the same per-connection Rust output.
 * FreeRDP owns negotiation, wave confirmations and decompression to PCM. */
typedef struct {
    rdpsndDevicePlugin base;
    Probe* owner;
    UINT rate, channels;
    BOOL compressed;
} ZrcSound;

static BOOL sound_supported(rdpsndDevicePlugin* dev, const AUDIO_FORMAT* format) {
    if(!format) return FALSE;
    if(format->wFormatTag!=WAVE_FORMAT_PCM) {
        Probe* p=((ZrcSound*)dev)->owner;
        return p->encoded && p->encoded(p->state,format,NULL,0)!=0;
    }
    return format->wBitsPerSample==16 &&
           format->nChannels>0 && format->nChannels<=8 &&
           format->nSamplesPerSec>=4000 && format->nSamplesPerSec<=192000;
}
static BOOL sound_open(rdpsndDevicePlugin* dev, const AUDIO_FORMAT* format, UINT32 latency) {
    (void)latency;
    if(!sound_supported(dev,format)) return FALSE;
    ZrcSound* out=(ZrcSound*)dev;
    out->compressed=format->wFormatTag!=WAVE_FORMAT_PCM;
    out->rate=format->nSamplesPerSec;
    out->channels=format->nChannels;
    return TRUE;
}
static UINT sound_play(rdpsndDevicePlugin* dev,const BYTE* bytes,size_t len) {
    ZrcSound* out=(ZrcSound*)dev;
    Probe* p=out->owner;
    return p->audio(p->state,out->rate,out->channels,bytes,len);
}
static UINT sound_play_ex(rdpsndDevicePlugin* dev,const AUDIO_FORMAT* f,const BYTE* data,size_t size) {
    ZrcSound* out=(ZrcSound*)dev;
    /* For a codec decoded by FreeRDP, PlayEx still receives the wire format
     * but Open saw PCM. Only bypass PCM for a decoder we supplied ourselves. */
    if(!out->compressed) return sound_play(dev,data,size);
    Probe* p=out->owner;
    return data && size && p->encoded ? p->encoded(p->state,f,data,size) : 0;
}
static BOOL sound_volume(rdpsndDevicePlugin* dev,UINT32 value) {
    Probe* p=((ZrcSound*)dev)->owner;
    p->audio(p->state,0,value,NULL,0);
    return TRUE;
}
static UINT32 sound_level(rdpsndDevicePlugin* dev) {
    (void)dev;
    return UINT32_MAX;
}
static void sound_close(rdpsndDevicePlugin* dev) {
    ZrcSound* out=(ZrcSound*)dev;
    if(out->rate) out->owner->audio(out->owner->state,1,0,NULL,0);
    out->rate=0;
}
static void sound_free(rdpsndDevicePlugin* dev) {
    free(dev);
}
static UINT VCAPITYPE sound_entry(PFREERDP_RDPSND_DEVICE_ENTRY_POINTS ep) {
    Probe* p=(Probe*)freerdp_rdpsnd_get_context(ep->rdpsnd);
    if(!p || !p->audio) return ERROR_INVALID_PARAMETER;
    ZrcSound* out=calloc(1,sizeof(*out));
    if(!out) return CHANNEL_RC_NO_MEMORY;
    out->owner=p;
    out->base.Open=sound_open;
    out->base.FormatSupported=sound_supported;
    out->base.GetVolume=sound_level;
    out->base.SetVolume=sound_volume;
    out->base.Play=sound_play;
    if(p->encoded) out->base.PlayEx=sound_play_ex;
    out->base.Close=sound_close;
    out->base.Free=sound_free;
    ep->pRegisterRdpsndDevice(ep->rdpsnd,&out->base);
    return CHANNEL_RC_OK;
}
#ifdef ZRC_LAB_AUDIO
#include "audio_lab.h"
#endif
static PVIRTUALCHANNELENTRY zrc_addin(LPCSTR name,LPCSTR subsystem,LPCSTR type,DWORD flags) {
#ifdef ZRC_LAB_AUDIO
    if(name && subsystem && !strcmp(name,"audin")) {
        union { PFREERDP_AUDIN_DEVICE_ENTRY device; PVIRTUALCHANNELENTRY entry; } fn;
        fn.device=tone_entry;
        return fn.entry;
    }
#endif
    if(name && subsystem && !strcmp(name,"rdpsnd") && !strcmp(subsystem,"zrc")) {
        union { PFREERDP_RDPSND_DEVICE_ENTRY device; PVIRTUALCHANNELENTRY entry; } fn;
        fn.device=sound_entry;
        return fn.entry;
    }
    return freerdp_channels_load_static_addin_entry(name,subsystem,type,flags);
}

static int check_cert(freerdp* client, const BYTE* pem, size_t len,
                      const char* host, UINT16 port, DWORD flags) {
    (void)host; (void)port;
    Probe* p=(Probe*)client->context;
    if (!pem || len > INT_MAX) return 0;
    BIO* bio=BIO_new_mem_buf(pem,(int)len);
    X509* cert=bio ? PEM_read_bio_X509(bio,NULL,NULL,NULL) : NULL;
    unsigned char digest[EVP_MAX_MD_SIZE];
    unsigned size=0;
    int ok=cert && X509_digest(cert,EVP_sha256(),digest,&size) && size==32 &&
           X509_cmp_current_time(X509_get0_notBefore(cert))<0 &&
           X509_cmp_current_time(X509_get0_notAfter(cert))>0;
    if(ok && (flags & VERIFY_CERT_FLAG_GATEWAY))
        ok=p->gateway_verify && p->gateway_verify(p->state,digest);
    else if(ok)
        ok=p->verify ? p->verify(p->state,digest) : p->pin && memcmp(digest,p->pin,32)==0;
    X509_free(cert); BIO_free(bio);
    p->rejected=!ok;
    return ok ? 2 : 0;
}

static BOOL begin_paint(rdpContext* ctx) {
    ctx->gdi->primary->hdc->hwnd->invalid->null=TRUE;
    return TRUE;
}
static BOOL end_paint(rdpContext* ctx) {
    Probe* p=(Probe*)ctx;
    rdpGdi* g=ctx->gdi;
    if (g->primary->hdc->hwnd->invalid->null || !g->primary_buffer) return TRUE;
    if (p->frame) {
        const HGDI_RGN rect=g->primary->hdc->hwnd->invalid;
        return p->frame(p->state,g->primary_buffer,g->stride,g->width,g->height,
                        rect->x,rect->y,rect->w,rect->h) ? TRUE : FALSE;
    }
    int pair=(g->width>96 && g->height>32 && g->stride>=97*4);
    const BYTE* row=pair ? g->primary_buffer + (size_t)32*g->stride : NULL;
    EnterCriticalSection(&p->guard);
    int action=p->sample(p->state,g->width,g->height,pair ? row[24*4]:0,pair ? row[96*4]:0,pair);
    if (action==1) p->request=1;
    if (action==2) p->finish=1;
    if (action==3) p->keys=1;
    LeaveCriticalSection(&p->guard);
    return TRUE;
}
static BOOL resized(rdpContext* c) {
    return gdi_resize(c->gdi,freerdp_settings_get_uint32(c->settings,FreeRDP_DesktopWidth),
                      freerdp_settings_get_uint32(c->settings,FreeRDP_DesktopHeight));
}
static UINT display_ready(DispClientContext* d,UINT32 n,UINT32 a,UINT32 b) {
    (void)a; (void)b;
    Probe* p=d->custom;
    EnterCriticalSection(&p->guard);
    p->max_displays=n;
    p->ready=1;
    LeaveCriticalSection(&p->guard);
    return CHANNEL_RC_OK;
}
/* The UI controls direction and focus. An empty initial format list
 * negotiates CLIPRDR without exposing any host data. */
static UINT clip_list(CliprdrClientContext* clip, UINT kind) {
    CLIPRDR_FORMAT formats[3]={{.formatId=CF_UNICODETEXT}};
    UINT n=kind?1:0;
    if(kind==2) {
        formats[0]=(CLIPRDR_FORMAT){0xC0FC,"PNG"};
        formats[1]=(CLIPRDR_FORMAT){0xC0FB,"image/png"};
        formats[2]=(CLIPRDR_FORMAT){CF_DIB,NULL};
        n=3;
    } else if(kind==3) {
        formats[0]=(CLIPRDR_FORMAT){0xC0FE,"FileGroupDescriptorW"};
        formats[1]=(CLIPRDR_FORMAT){0xC0FD,"Preferred DropEffect"};
        n=2;
    }
    CLIPRDR_FORMAT_LIST list={.common.msgType=CB_FORMAT_LIST,.numFormats=n,.formats=n?formats:NULL};
    return clip->ClientFormatList(clip,&list);
}
static UINT clip_caps(CliprdrClientContext* clip,const CLIPRDR_CAPABILITIES* caps) {
    Probe* p=clip->custom;
    if(caps->cCapabilitiesSets && caps->capabilitySets &&
       caps->capabilitySets->capabilitySetType==CB_CAPSTYPE_GENERAL &&
       caps->capabilitySets->capabilitySetLength>=sizeof(CLIPRDR_GENERAL_CAPABILITY_SET)) {
        const CLIPRDR_GENERAL_CAPABILITY_SET* general=(const void*)caps->capabilitySets;
        p->stream_files=(general->generalFlags&CB_STREAM_FILECLIP_ENABLED)!=0;
    }
    return CHANNEL_RC_OK;
}
static UINT clip_next(CliprdrClientContext* clip,ClipPacket* packet,UINT action) {
    Probe* p=clip->custom;
    if(action==1) {
        CLIPRDR_FORMAT_DATA_REQUEST request={.common.msgType=CB_FORMAT_DATA_REQUEST,
                                             .requestedFormatId=packet->format};
        if(clip->ClientFormatDataRequest(clip,&request)!=CHANNEL_RC_OK) {
            /* A transport error cannot be fixed by requesting a new format.
             * Complete the request with an empty payload, not a peer refusal. */
            BYTE empty=0;
            p->exchange(p->state,2,packet,&empty,0);
        }
    } else if(action==2) {
        CLIPRDR_FILE_CONTENTS_REQUEST request={.common.msgType=CB_FILECONTENTS_REQUEST,
            .streamId=packet->stream,.listIndex=packet->index,.dwFlags=packet->flags,
            .nPositionLow=packet->low,.nPositionHigh=packet->high,.cbRequested=packet->count};
        if(clip->ClientFileContentsRequest(clip,&request)!=CHANNEL_RC_OK)
            p->exchange(p->state,3,packet,NULL,0);
    }
    return CHANNEL_RC_OK;
}
static UINT clip_file_received(CliprdrClientContext* clip,const CLIPRDR_FILE_CONTENTS_RESPONSE* msg) {
    Probe* p=clip->custom;
    ClipPacket packet={.stream=msg->streamId};
    const BOOL ok=msg->common.msgFlags==CB_RESPONSE_OK && msg->requestedData;
    UINT action=p->exchange(p->state,3,&packet,ok?(BYTE*)msg->requestedData:NULL,ok?msg->cbRequested:0);
    return clip_next(clip,&packet,action);
}
static UINT clip_file_request(CliprdrClientContext* clip,const CLIPRDR_FILE_CONTENTS_REQUEST* msg) {
    Probe* p=clip->custom;
    ClipPacket packet={.stream=msg->streamId,.index=msg->listIndex,.flags=msg->dwFlags,
        .low=msg->nPositionLow,.high=msg->nPositionHigh,.count=msg->cbRequested};
    UINT cap=msg->dwFlags==FILECONTENTS_SIZE?8:msg->cbRequested;
    BYTE* data=cap && cap<=4*1024*1024 ? OPENSSL_malloc(cap) : NULL;
    UINT len=data ? p->exchange(p->state,5,&packet,data,cap) : 0;
    CLIPRDR_FILE_CONTENTS_RESPONSE response={.common.msgType=CB_FILECONTENTS_RESPONSE,
        .common.msgFlags=len?CB_RESPONSE_OK:CB_RESPONSE_FAIL,.common.dataLen=4+len,
        .streamId=msg->streamId,.cbRequested=len,.requestedData=data};
    UINT rc=clip->ClientFileContentsResponse(clip,&response);
    if(data) OPENSSL_clear_free(data,cap);
    return rc;
}
static UINT clip_ready(CliprdrClientContext* clip, const CLIPRDR_MONITOR_READY* msg) {
    (void)msg;
    Probe* p=clip->custom;
    p->clipboard(p->state,0,NULL,0);
    CLIPRDR_GENERAL_CAPABILITY_SET general={
        .capabilitySetType=CB_CAPSTYPE_GENERAL,.capabilitySetLength=CB_CAPSTYPE_GENERAL_LEN,
        .version=CB_CAPS_VERSION_2,.generalFlags=CB_USE_LONG_FORMAT_NAMES
    };
    if(p->exchange) {
        ClipPacket pkt={.flags=p->stream_files ? CB_STREAM_FILECLIP_ENABLED : 0};
        p->exchange(p->state,0,&pkt,NULL,0);
        general.generalFlags|=CB_STREAM_FILECLIP_ENABLED;
    }
    CLIPRDR_CAPABILITIES caps={.cCapabilitiesSets=1,.capabilitySets=(CLIPRDR_CAPABILITY_SET*)&general};
    UINT rc=clip->ClientCapabilities(clip,&caps);
    return rc==CHANNEL_RC_OK ? clip_list(clip,FALSE) : rc;
}
static UINT clip_ack(CliprdrClientContext* clip, const CLIPRDR_FORMAT_LIST_RESPONSE* msg) {
    Probe* p=clip->custom;
    p->clipboard(p->state,msg->common.msgFlags==CB_RESPONSE_OK?1:2,NULL,0);
    return CHANNEL_RC_OK;
}
/* Events 4/5 ask Rust whether to request Unicode text. Old callbacks
 * ignore these events and continue to support explicit outbound pastes. */
static UINT clip_request(CliprdrClientContext* clip) {
    CLIPRDR_FORMAT_DATA_REQUEST request={.common.msgType=CB_FORMAT_DATA_REQUEST,
                                         .requestedFormatId=CF_UNICODETEXT};
    UINT rc=clip->ClientFormatDataRequest(clip,&request);
    if (rc!=CHANNEL_RC_OK) {
        Probe* p=clip->custom;
        p->clipboard(p->state,5,NULL,0);
    }
    return rc;
}
static UINT clip_remote(CliprdrClientContext* clip, const CLIPRDR_FORMAT_LIST* list) {
    Probe* p=clip->custom;
    ClipPacket pkt={0};
    for(UINT32 i=0;i<list->numFormats && i<1024;++i) {
        const CLIPRDR_FORMAT* fmt=&list->formats[i];
        /* On format lists index records classic DIB even when V5 wins. */
        if(fmt->formatId==CF_DIB) pkt.index=CF_DIB;
        if(fmt->formatId==CF_UNICODETEXT) pkt.format=CF_UNICODETEXT;
        else if(fmt->formatId==CF_DIBV5 || (fmt->formatId==CF_DIB && !pkt.flags)) pkt.flags=fmt->formatId;
        else if(fmt->formatName && (!strcmp(fmt->formatName,"PNG") || !strcmp(fmt->formatName,"image/png"))) pkt.low=fmt->formatId;
        else if(fmt->formatName && !strcmp(fmt->formatName,"FileGroupDescriptorW")) pkt.high=fmt->formatId;
    }
    CLIPRDR_FORMAT_LIST_RESPONSE ack={.common.msgType=CB_FORMAT_LIST_RESPONSE,
                                     .common.msgFlags=CB_RESPONSE_OK};
    UINT rc=clip->ClientFormatListResponse(clip,&ack);
    if (rc!=CHANNEL_RC_OK) return rc;
    if(p->exchange) {
        UINT action=p->exchange(p->state,1,&pkt,NULL,0);
        return clip_next(clip,&pkt,action);
    }
    return p->clipboard(p->state,4,NULL,pkt.format?1u:0u) ? clip_request(clip) : CHANNEL_RC_OK;
}
static UINT clip_received(CliprdrClientContext* clip, const CLIPRDR_FORMAT_DATA_RESPONSE* msg) {
    Probe* p=clip->custom;
    const BOOL ok=msg->common.msgFlags==CB_RESPONSE_OK && msg->requestedFormatData;
    if(p->exchange) {
        ClipPacket pkt={0};
        UINT action=p->exchange(p->state,2,&pkt,ok?(BYTE*)msg->requestedFormatData:NULL,ok?msg->common.dataLen:0);
        return clip_next(clip,&pkt,action);
    }
    /* The borrowed response is read-only for the duration of event 5. */
    if (p->clipboard(p->state,5,ok?(BYTE*)msg->requestedFormatData:NULL,
                     ok?msg->common.dataLen:0))
        return clip_request(clip);
    return CHANNEL_RC_OK;
}
static UINT clip_data(CliprdrClientContext* clip, const CLIPRDR_FORMAT_DATA_REQUEST* msg) {
    Probe* p=clip->custom;
    ClipPacket pkt={.format=msg->requestedFormatId};
    unsigned cap=p->exchange?p->exchange(p->state,4,&pkt,NULL,0):
                 (pkt.format==CF_UNICODETEXT?p->clipboard(p->state,3,NULL,0):0);
    BYTE* data=cap && cap<=(p->exchange?64u:1u)*1024*1024 ? OPENSSL_malloc(cap) : NULL;
    unsigned len=data?(p->exchange?p->exchange(p->state,4,&pkt,data,cap):p->clipboard(p->state,3,data,cap)):0;
    CLIPRDR_FORMAT_DATA_RESPONSE response={.common.msgType=CB_FORMAT_DATA_RESPONSE,
        .common.msgFlags=len?CB_RESPONSE_OK:CB_RESPONSE_FAIL,.common.dataLen=len,
        .requestedFormatData=data};
    UINT rc=clip->ClientFormatDataResponse(clip,&response);
    if(data) OPENSSL_clear_free(data,cap);
    return rc;
}
static void opened(void* context,const ChannelConnectedEventArgs* e) {
    Probe* p=context;
    if (!strcmp(e->name,DISP_DVC_CHANNEL_NAME)) {
        EnterCriticalSection(&p->guard);
        p->display=e->pInterface;
        p->display->custom=p;
        p->display->DisplayControlCaps=display_ready;
        LeaveCriticalSection(&p->guard);
    }
    if (p->clipboard && !strcmp(e->name,CLIPRDR_SVC_CHANNEL_NAME) && e->pInterface) {
        EnterCriticalSection(&p->guard);
        p->clip=e->pInterface;
        p->clip->custom=p;
        p->stream_files=FALSE;
        if(p->exchange) {
            p->clip->ServerCapabilities=clip_caps;
            p->clip->ServerFileContentsRequest=clip_file_request;
            p->clip->ServerFileContentsResponse=clip_file_received;
        }
        p->clip->MonitorReady=clip_ready;
        p->clip->ServerFormatList=clip_remote;
        p->clip->ServerFormatListResponse=clip_ack;
        p->clip->ServerFormatDataRequest=clip_data;
        p->clip->ServerFormatDataResponse=clip_received;
        LeaveCriticalSection(&p->guard);
    }
    freerdp_client_OnChannelConnectedEventHandler(context,e);
}
static void closed(void* context,const ChannelDisconnectedEventArgs* e) {
    Probe* p=context;
    if (!strcmp(e->name,DISP_DVC_CHANNEL_NAME)) {
        EnterCriticalSection(&p->guard);
        p->ready=0;
        p->display=NULL;
        LeaveCriticalSection(&p->guard);
    }
    if (p->clipboard && !strcmp(e->name,CLIPRDR_SVC_CHANNEL_NAME)) {
        EnterCriticalSection(&p->guard);
        p->clip=NULL;
        p->clipboard(p->state,0,NULL,0);
        LeaveCriticalSection(&p->guard);
    }
    freerdp_client_OnChannelDisconnectedEventHandler(context,e);
}
static BOOL pre(freerdp* client) {
    return PubSub_SubscribeChannelConnected(client->context->pubSub,opened)>=0 &&
           PubSub_SubscribeChannelDisconnected(client->context->pubSub,closed)>=0;
}
static BOOL pointer_visible(rdpContext* context) {
    Probe* p=(Probe*)context;
    if (p->cursor) p->cursor(p->state,0);
    return TRUE;
}
static BOOL pointer_bitmap(rdpContext* context,rdpPointer* pointer) {
    Probe* p=(Probe*)context;
    if (!p->shape || !pointer || !context->gdi) return pointer_visible(context);
    const UINT32 w=pointer->width, h=pointer->height;
    if (!w || !h || w>384 || h>384 || pointer->xPos>=w || pointer->yPos>=h)
        return pointer_visible(context);

    /* Set is invoked both for new shapes and when the server selects a cached pointer.
       Let FreeRDP handle scanline order, depth, palette and AND/XOR masks. */
    BYTE* rgba=calloc((size_t)w*h,4);
    if (!rgba) return pointer_visible(context);
    const BOOL valid=freerdp_image_copy_from_pointer_data(
        rgba,PIXEL_FORMAT_RGBA32,w*4,0,0,w,h,
        pointer->xorMaskData,pointer->lengthXorMask,pointer->andMaskData,
        pointer->lengthAndMask,pointer->xorBpp,&context->gdi->palette);
    if (valid) p->shape(p->state,rgba,w,h,pointer->xPos,pointer->yPos);
    free(rgba);
    return valid ? TRUE : pointer_visible(context);
}
static BOOL pointer_hidden(rdpContext* context) {
    Probe* p=(Probe*)context;
    if (p->cursor) p->cursor(p->state,1);
    return TRUE;
}
static BOOL post(freerdp* client) {
    if(!gdi_init(client,PIXEL_FORMAT_BGRA32)) return FALSE;
    if (((Probe*)client->context)->cursor) {
        rdpPointer pointer = *client->context->graphics->Pointer_Prototype;
        pointer.SetNull = pointer_hidden;
        pointer.SetDefault = pointer_visible;
        pointer.Set = pointer_bitmap;
        graphics_register_pointer(client->context->graphics, &pointer);
    }
    client->context->update->BeginPaint=begin_paint;
    client->context->update->EndPaint=end_paint;
    client->context->update->DesktopResize=resized;
    return TRUE;
}
static void disconnected(freerdp* client) {
    PubSub_UnsubscribeChannelConnected(client->context->pubSub,opened);
    PubSub_UnsubscribeChannelDisconnected(client->context->pubSub,closed);
    gdi_free(client);
}
static BOOL setup(freerdp* client,rdpContext* ctx) {
    InitializeCriticalSection(&((Probe*)ctx)->guard);
    client->VerifyX509Certificate=check_cert;
    client->PreConnect=pre;
    client->PostConnect=post;
    client->PostDisconnect=disconnected;
    return TRUE;
}
static void release(freerdp* client,rdpContext* ctx) {
    (void)client;
    DeleteCriticalSection(&((Probe*)ctx)->guard);
}

EXPORT int zrc_probe_v1(const char* host,unsigned port,const unsigned char* pin,
                         const char* user,const char* pass,void* state,sample_fn sample) {
    RDP_CLIENT_ENTRY_POINTS ep={0};
    if(!WLog_SetLogLevel(WLog_GetRoot(),WLOG_FATAL)) return -1;
    ep.Version=RDP_CLIENT_INTERFACE_VERSION;
    ep.Size=sizeof(RDP_CLIENT_ENTRY_POINTS_V1);
    ep.ContextSize=sizeof(Probe);
    ep.ClientNew=setup;
    ep.ClientFree=release;
    rdpContext* c=freerdp_client_context_new(&ep);
    if(!c) return -1;
    Probe* p=(Probe*)c;
    p->state=state; p->sample=sample; p->pin=pin;
    rdpSettings* s=c->settings;
    int result=-2;
#define SET(type,key,val) if(!freerdp_settings_set_##type(s,FreeRDP_##key,(val))) goto done
    SET(string,ServerHostname,host);
    SET(uint32,ServerPort,port);
    SET(uint32,DesktopWidth,800);
    SET(uint32,DesktopHeight,600);
    SET(uint32,ColorDepth,32);
    SET(uint32,TcpConnectTimeout,6000);
    SET(bool,NlaSecurity,FALSE);
    SET(bool,RdpSecurity,FALSE);
    SET(bool,TlsSecurity,TRUE);
    SET(bool,ExternalCertificateManagement,TRUE);
    SET(bool,AuthenticationOnly,FALSE);
    SET(bool,AutoReconnectionEnabled,FALSE);
    SET(bool,SupportDisplayControl,TRUE);
    SET(bool,DynamicResolutionUpdate,TRUE);
    SET(bool,SupportDynamicChannels,TRUE);
    SET(bool,RedirectClipboard,FALSE);
    SET(bool,RedirectDrives,FALSE);
    SET(bool,RedirectPrinters,FALSE);
    SET(bool,AudioPlayback,FALSE);
    SET(bool,AudioCapture,FALSE);
    SET(bool,SupportGraphicsPipeline,FALSE);
    SET(bool,RemoteFxCodec,FALSE);
    SET(bool,SoftwareGdi,TRUE);
    SET(string,Username,user);
    SET(string,Password,pass);
    SET(bool,AutoLogonEnabled,*pass!=0);
    if(!freerdp_connect(c->instance)) {
        result=p->rejected ? 3 : -3;
        goto done;
    }
    result=-4;
    UINT64 deadline=GetTickCount64()+12000;
    while (!freerdp_shall_disconnect_context(c) && GetTickCount64()<deadline) {
        EnterCriticalSection(&p->guard);
        int finish=p->finish;
        int keys=p->keys;
        p->keys=0;
        UINT rc=0;
        if (p->request && p->ready && p->display) {
            DISPLAY_CONTROL_MONITOR_LAYOUT layout={0};
            layout.Flags=DISPLAY_CONTROL_MONITOR_PRIMARY;
            layout.Width=1024; layout.Height=768;
            layout.PhysicalWidth=271; layout.PhysicalHeight=203;
            layout.DesktopScaleFactor=100; layout.DeviceScaleFactor=100;
            rc=p->display->SendMonitorLayout(p->display,1,&layout);
            p->request=0;
        }
        LeaveCriticalSection(&p->guard);
        if (rc) {result=-5;break;}
        if (finish) {result=0;break;}
        if (keys) {
            if (strcmp(host,"127.0.0.1")!=0) {result=-6;break;}
            const unsigned seq[]={0x1d,0x138,0x31,0x231,0x338,0x21d,0x138,0x31,0x231,0x338};
            for(size_t i=0;i<sizeof(seq)/sizeof(seq[0]);i++) {
                if(!freerdp_input_send_keyboard_event_ex(c->input,!(seq[i]&0x200),FALSE,seq[i]&0x1ff)){
                    result=-6;break;
                }
            }
            if(result==-6) break;
        }
        HANDLE handles[MAXIMUM_WAIT_OBJECTS]={0};
        DWORD count=freerdp_get_event_handles(c,handles,MAXIMUM_WAIT_OBJECTS);
        if (!count || count>MAXIMUM_WAIT_OBJECTS) break;
        DWORD wait=WaitForMultipleObjects(count,handles,FALSE,50);
        if(wait==WAIT_FAILED || !freerdp_check_event_handles(c)) break;
    }
    freerdp_disconnect(c->instance);
done:
    freerdp_client_context_free(c);
    return result;
}

/* Desktop ABI. Rust owns the state and all callbacks are synchronous.
 * Input is polled in limited batches so network processing cannot starve. */
typedef unsigned (*pace_fn)(void*, uint64_t, uint64_t);
typedef void (*stats_fn)(void*, uint64_t, uint64_t, uint64_t, int);

/* Keep command counts separate from pictures that reached the decoder. */
typedef struct {
    uint64_t frames, pending, avc_commands, avc_bytes, avc420, avc444;
    uint64_t errors, buffered, decode_ns, planar_bytes, progressive_bytes;
} VideoStats;
typedef void (*video_fn)(void*, const VideoStats*);

static void report_stats(rdpContext* c, void* state, stats_fn stats, video_fn video) {
    VideoStats vstats={0};
    uint64_t rx=0, tx=0, rtt=0, base=0;
    int gfx=0;
    for(size_t i=0;i<freerdp_client_stats_max_index();i++) {
        const char* key=freerdp_client_stats_name_for_index(i);
        if(!key) continue;
        uint64_t v=freerdp_client_stats_value_for_index(c,i);
        if(!strcmp(key,"NETWORK_BYTES_RECEIVED")) rx=v;
        else if(!strcmp(key,"NETWORK_BYTES_SENT")) tx=v;
        else if(!strcmp(key,"NETWORK_RTT_AVERAGE_MS")) rtt=v;
        else if(!strcmp(key,"NETWORK_RTT_BASE_MS")) base=v;
        else if(!strcmp(key,"GFX_CAPS_VERSION") && v) gfx=1;
        else if(!strcmp(key,"RDPGFX_FRAMES_DECODED")) vstats.frames=v;
        else if(!strcmp(key,"RDPGFX_FRAMES_UNACKNOWLEDGED")) vstats.pending=v;
        else if(v && !strcmp(key,"RDPGFX_CODECID_PLANAR_BYTES")) vstats.planar_bytes=v;
        else if(v && strstr(key,"CAPROGRESSIVE") && strstr(key,"_BYTES")) vstats.progressive_bytes+=v;
        else if(v && (strstr(key,"AVC420") || strstr(key,"AVC444"))) {
            if(strstr(key,"_BYTES")) vstats.avc_bytes+=v;
            else if(strstr(key,"_PICTURES")) {
                if(strstr(key,"AVC420")) vstats.avc420+=v;
                else vstats.avc444+=v;
            }
            else if(strstr(key,"_FAILED")) vstats.errors+=v;
            else if(strstr(key,"_NO_PICTURE")) vstats.buffered+=v;
            else if(strstr(key,"_DECODE_NS_SUM")) vstats.decode_ns+=v;
            else if(!strcmp(key,"RDPGFX_CODECID_AVC420") ||
                    !strcmp(key,"RDPGFX_CODECID_AVC444") ||
                    !strcmp(key,"RDPGFX_CODECID_AVC444v2")) vstats.avc_commands+=v;
        }
    }
    if(vstats.avc420 || vstats.avc444) gfx=2;
    stats(state,rx,tx,rtt?rtt:base,gfx);
    if(video) video(state,&vstats);
}

typedef struct {
    size_t size;
    const char* drive;
    int printers;
} ZrcOptions;

typedef struct {
    ZrcOptions local;
    int (*socket_once)(void*);
    const char* gateway;
    unsigned gateway_port;
    verify_fn gateway_verify;
} ZrcOptionsV12;

typedef struct { INT32 x, y, width, height; } ZrcScreen;
typedef struct {
    ZrcOptionsV12 connection;
    const ZrcScreen* screens;
    size_t count;
} ZrcOptionsV13;

static int tunnel_connect(rdpContext* context,rdpSettings* settings,const char* hostname,
                          int port,DWORD timeout) {
    (void)settings; (void)hostname; (void)port; (void)timeout;
    Probe* p=(Probe*)context;
    return p->socket_once ? p->socket_once(p->state) : -1;
}

EXPORT int zrc_printers_available(void) {
#if defined(_WIN32) || defined(WITH_CUPS) || defined(ZRC_WITH_CUPS)
    return 1;
#else
    return 0;
#endif
}

typedef UINT32 (*monitor_fn)(void*, ZrcScreen*, UINT32);

static BOOL monitor_layout(const ZrcScreen* src, UINT32 count, DISPLAY_CONTROL_MONITOR_LAYOUT* dst) {
    if (!count || count>16) return FALSE;
    for (UINT32 i=0;i<count;i++) {
        const ZrcScreen* r=&src[i];
        if (r->width<200 || r->height<200 || r->width>8192 || r->height>8192 ||
            r->x < -8192 || r->x > 8192 || r->y < -8192 || r->y > 8192 ||
            ((i==0) != (r->x==0 && r->y==0))) return FALSE;
        DISPLAY_CONTROL_MONITOR_LAYOUT m={0};
        m.Flags=(i==0) ? DISPLAY_CONTROL_MONITOR_PRIMARY : 0;
        m.Left=r->x; m.Top=r->y;
        m.Width=(UINT32)r->width; m.Height=(UINT32)r->height;
        m.PhysicalWidth=m.Width*254u/960u;
        m.PhysicalHeight=m.Height*254u/960u;
        m.DesktopScaleFactor=100; m.DeviceScaleFactor=100;
        dst[i]=m;
    }
    return TRUE;
}

EXPORT int zrc_session_v16(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape, int graphics, stats_fn stats,
                          audio_fn audio, int microphone, exchange_fn exchange, pace_fn pace,
                          unsigned network, const ZrcOptionsV13* config, video_fn video, monitor_fn changed, encoded_fn encoded) {
    const ZrcOptionsV12* extra=config ? &config->connection : NULL;
    const ZrcOptions* options=extra ? &extra->local : NULL;
    if (options && options->size!=sizeof(ZrcOptionsV13)) return -8;
    RDP_CLIENT_ENTRY_POINTS ep={0};
    ep.Version=RDP_CLIENT_INTERFACE_VERSION;
    ep.Size=sizeof(RDP_CLIENT_ENTRY_POINTS_V1);
    ep.ContextSize=sizeof(Probe);
    ep.ClientNew=setup;
    ep.ClientFree=release;
    WLog_SetLogLevel(WLog_GetRoot(),WLOG_FATAL);
#ifdef _WIN32
    // A desktop session can be the first user of sockets in this process.
    WSADATA winsock;
    if(WSAStartup(MAKEWORD(2,2),&winsock)!=0) return -1;
#endif
    rdpContext* c=freerdp_client_context_new(&ep);
    if (!c) {
#ifdef _WIN32
        WSACleanup();
#endif
        return -1;
    }
    Probe* p=(Probe*)c;
    p->state=state;
    p->verify=verify;
    p->audio=audio;
    p->encoded=encoded;
    p->cursor=cursor;
    p->shape=shape;
    p->clipboard=clipboard;
    p->exchange=exchange;
    p->frame=frame;
    rdpSettings* s=c->settings;
    int result=-2;
#define OPT(type,key,value) if(!freerdp_settings_set_##type(s,FreeRDP_##key,value)) goto done
    OPT(string,ServerHostname,host);
    OPT(uint32,ServerPort,port);
    OPT(string,Username,user);
    if(*domain) {OPT(string,Domain,domain);}
    OPT(string,Password,password);
    OPT(bool,AutoLogonEnabled,*password!=0);
    OPT(bool,NlaSecurity,nla!=0);
    OPT(bool,TlsSecurity,nla==0);
    OPT(bool,RdpSecurity,FALSE);
    OPT(bool,ExternalCertificateManagement,TRUE);
    OPT(bool,AuthenticationOnly,FALSE);
    if(extra && extra->socket_once) {
        const rdpTransportIo* io=freerdp_get_io_callbacks(c);
        if(!io || extra->gateway) goto done;
        rdpTransportIo custom=*io;
        custom.TCPConnect=tunnel_connect;
        if(!freerdp_set_io_callbacks(c,&custom)) goto done;
        p->socket_once=extra->socket_once;
        OPT(uint32,ProxyType,PROXY_TYPE_IGNORE);
    }
    if(extra && extra->gateway) {
        if(!extra->gateway_verify || !extra->gateway_port || !nla || !*user || !*password)
            goto done;
        p->gateway_verify=extra->gateway_verify;
        if(!freerdp_set_gateway_usage_method(s,TSC_PROXY_MODE_DIRECT)) goto done;
        OPT(string,GatewayHostname,extra->gateway);
        OPT(uint32,GatewayPort,extra->gateway_port);
        OPT(bool,GatewayHttpTransport,TRUE);
        OPT(bool,GatewayRpcTransport,TRUE);
        OPT(bool,GatewayUseSameCredentials,TRUE);
        OPT(string,GatewayUsername,user);
        if(*domain) {OPT(string,GatewayDomain,domain);}
        OPT(string,GatewayPassword,password);
    }
    OPT(bool,SupportDynamicChannels,TRUE);
    OPT(bool,SupportDisplayControl,TRUE);
    OPT(bool,DynamicResolutionUpdate,TRUE);
    OPT(bool,AutoReconnectionEnabled,FALSE);
    if (network) {
        if (!freerdp_set_connection_type(s,network)) goto done;
        OPT(bool,CompressionEnabled,network!=CONNECTION_TYPE_LAN);
    }
    OPT(bool,TcpKeepAlive,TRUE);
    OPT(bool,RedirectClipboard,clipboard!=NULL);
    OPT(bool,RedirectDrives,FALSE);
    OPT(bool,RedirectPrinters,FALSE);
    if(options && options->drive) {
        const char* const drive[]={"drive","ZRemote",options->drive};
        if(!freerdp_client_add_device_channel(s,3,drive) ||
           !freerdp_device_collection_find_type(s,RDPDR_DTYP_FILESYSTEM)) {
            result=-8;
            goto done;
        }
    }
    if(options && options->printers) {
        if(!zrc_printers_available()) { result=-9; goto done; }
        OPT(bool,RedirectPrinters,TRUE);
        OPT(bool,DeviceRedirection,TRUE);
    }
    /* The client context installs its default add-in provider at creation.
     * The provider is process-wide, but device instances belong to their rdpContext. */
    if(freerdp_register_addin_provider(zrc_addin,0)!=CHANNEL_RC_OK) goto done;
    OPT(bool,AudioPlayback,audio!=NULL);
#ifdef ZRC_LAB_AUDIO
    if(microphone) goto done;
    const char* const capture_args[]={"audin","sys:zrc-test"};
    if(!freerdp_client_add_dynamic_channel(s,2,capture_args)) goto done;
    OPT(bool,AudioCapture,TRUE);
#else
    OPT(bool,AudioCapture,microphone!=0);
#endif
    if(audio) {
        const char* const args[]={"rdpsnd","sys:zrc","latency:70"};
        if(!freerdp_client_add_static_channel(s,3,args) ||
           !freerdp_client_add_dynamic_channel(s,3,args)) goto done;
    }
    BOOL avc=FALSE;
#ifdef WITH_GFX_H264
    if(graphics) {
        H264_CONTEXT* decoder=h264_context_new(FALSE);
        if(decoder) { avc=TRUE; h264_context_free(decoder); }
    }
#endif
    OPT(bool,SupportGraphicsPipeline,graphics!=0);
    OPT(bool,GfxH264,avc);
    OPT(bool,GfxAVC444,FALSE);
    OPT(bool,GfxAVC444v2,FALSE);
    OPT(bool,NetworkAutoDetect,TRUE);
    OPT(bool,RemoteFxCodec,FALSE);
    OPT(bool,SoftwareGdi,TRUE);
    if (layout) {OPT(uint32,KeyboardLayout,layout);}
    OPT(uint32,DesktopWidth,width);
    OPT(uint32,DesktopHeight,height);
    OPT(uint32,ColorDepth,32);
    OPT(uint32,TcpConnectTimeout,8000);
    if(config && config->count>1) {
        rdpMonitor monitors[16]={0};
        if(!config->screens || config->count<2 || config->count>16) goto done;
        for(size_t i=0;i<config->count;i++) {
            const ZrcScreen* r=&config->screens[i];
            if(r->width<200 || r->height<200 || r->width>8192 || r->height>8192) goto done;
            monitors[i].x=r->x;
            monitors[i].y=r->y;
            monitors[i].width=r->width;
            monitors[i].height=r->height;
            monitors[i].orig_screen=(UINT32)i;
            monitors[i].is_primary=(r->x==0 && r->y==0);
            monitors[i].attributes.desktopScaleFactor=100;
            monitors[i].attributes.deviceScaleFactor=100;
        }
        OPT(bool,UseMultimon,TRUE);
        OPT(bool,SpanMonitors,FALSE);
        OPT(bool,SupportMonitorLayoutPdu,TRUE);
        if(!freerdp_settings_set_monitor_def_array_sorted(s,monitors,config->count)) goto done;
    }
#undef OPT
    if(!freerdp_connect(c->instance)) {
        result=(int)freerdp_get_last_error(c);
        if (p->rejected) result=-3;
        else if (result==FREERDP_ERROR_CONNECT_FAILED || result==FREERDP_ERROR_CONNECT_TRANSPORT_FAILED ||
                 result==FREERDP_ERROR_DNS_ERROR || result==FREERDP_ERROR_DNS_NAME_NOT_FOUND) result=-7;
        else if (!result) result=-4;
        goto done;
    }
    result=-5;
    UINT64 next_report=0;
    UINT64 next_display=0;
    UINT32 pending_count=0;
    DISPLAY_CONTROL_MONITOR_LAYOUT pending[16]={0};
    while (!freerdp_shall_disconnect_context(c)) {
        if(stats && GetTickCount64()>=next_report) {
            report_stats(c,state,stats,video);
            next_report=GetTickCount64()+1000;
        }
        if(changed && config && config->count && GetTickCount64()>=next_display) {
            next_display=GetTickCount64()+750;
            ZrcScreen screens[16]={0};
            UINT32 n=changed(state,screens,16);
            if(n) pending_count=monitor_layout(screens,n,pending) ? n : 0;
        }
        for (int count=0;count<64;count++) {
            unsigned short input[3]={0};
            int kind=next(state,input);
            if(!kind) break;
            if(kind<0) {result=0;goto exit_loop;}
            if(kind==1 && !freerdp_input_send_keyboard_event_ex(c->input,input[1],FALSE,input[0])) goto exit_loop;
            if(kind==2) {
                if (input[0] & (PTR_FLAGS_WHEEL | PTR_FLAGS_HWHEEL)) {
                    if(!freerdp_client_send_wheel_event(&p->common,input[0])) goto exit_loop;
                } else if(!freerdp_input_send_mouse_event(c->input,input[0],input[1],input[2])) goto exit_loop;
            }
            if(kind==3) {
                const ZrcScreen single={.width=input[0],.height=input[1]};
                pending_count=monitor_layout(&single,1,pending) ? 1 : 0;
            }
            if(kind==6 && c->gdi && c->gdi->width>0 && c->gdi->height>0 &&
               c->update && c->update->RefreshRect && freerdp_settings_get_bool(c->settings,FreeRDP_RefreshRect)) {
                const RECTANGLE_16 area={0,0,(UINT16)(c->gdi->width-1),(UINT16)(c->gdi->height-1)};
                if(!c->update->RefreshRect(c,1,&area)) {result=-7;goto exit_loop;}
            }
            if(kind==5 && c->gdi) {
                /* v5. Best effort only. Never suspend transport, clipboard or
                 * session control. Restore from GDI even with a static server. */
                rdpGdi* g=c->gdi;
                if (freerdp_settings_get_bool(s,FreeRDP_SuppressOutput) &&
                    c->update && c->update->SuppressOutput) {
                    BOOL sent=gdi_send_suppress_output(g,input[0]!=0);
                    (void)sent;
                }
                if (!input[0] && g->primary_buffer && g->width>0 && g->height>0)
                    p->frame(p->state,g->primary_buffer,g->stride,g->width,g->height,
                             0,0,g->width,g->height);
            }
            if(kind==4 && p->clipboard) {
                EnterCriticalSection(&p->guard);
                if(!p->clip || clip_list(p->clip,p->exchange?input[0]:1)!=CHANNEL_RC_OK)
                    p->clipboard(p->state,2,NULL,0);
                LeaveCriticalSection(&p->guard);
            }
        }
        if (pending_count) {
            EnterCriticalSection(&p->guard);
            if (p->ready && p->display) {
                /* Never send a truncated topology, or terminate a usable desktop
                 * when a server cannot satisfy the latest display request. */
                if (pending_count<=p->max_displays) {
                    UINT rc=p->display->SendMonitorLayout(p->display,pending_count,pending);
                    (void)rc;
                }
                pending_count=0;
            }
            LeaveCriticalSection(&p->guard);
        }
        HANDLE handles[MAXIMUM_WAIT_OBJECTS]={0};
        DWORD count=freerdp_get_event_handles(c,handles,MAXIMUM_WAIT_OBJECTS);
        if(!count || count>MAXIMUM_WAIT_OBJECTS) break;
        // Pace PDU reads only. Continue pumping local input, cancellation and
        // layout requests on each iteration, even behind a large bitmap.
        if(pace) {
            UINT64 rx=0, tx=0;
            if(freerdp_get_stats(c->rdp,&rx,&tx,NULL,NULL)) {
                unsigned delay=pace(state,rx,tx);
                if(delay) {
                    Sleep(delay>8 ? 8 : delay);
                    continue;
                }
            }
        }
        DWORD status=WaitForMultipleObjects(count,handles,FALSE,8);
        if(status==WAIT_FAILED) break;
        if(!freerdp_check_event_handles(c)) {
#if defined(__linux__)
            /* FreeRDP 3.35 signals this specific error after the ALSA capture
             * thread exits on open/configuration failure. Acknowledge only
             * that event. Leave transport and other channel errors intact. */
            if(microphone && audio && !freerdp_get_last_error(c) &&
               !freerdp_shall_disconnect_context(c) &&
               getChannelError(c)==CHANNEL_RC_INITIALIZATION_ERROR &&
               strcmp(getChannelErrorDescription(c),"audin_alsa_thread_func reported an error")==0) {
                clearChannelError(c);
                audio(state,2,0,NULL,0);
                continue;
            }
#endif
            break;
        }
    }
exit_loop:
    if(result==-5 && !freerdp_error_info(c->instance)) {
        UINT32 err=freerdp_get_last_error(c);
        if(err==FREERDP_ERROR_CONNECT_TRANSPORT_FAILED || !err) result=-7;
    }
    freerdp_disconnect(c->instance);
done:
    freerdp_client_context_free(c);
#ifdef _WIN32
    WSACleanup();
#endif
    return result;
}

EXPORT int zrc_session_v15(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape, int graphics, stats_fn stats,
                          audio_fn audio, int microphone, exchange_fn exchange, pace_fn pace,
                          unsigned network, const ZrcOptionsV13* config, video_fn video, monitor_fn changed) {
    return zrc_session_v16(host,port,user,domain,password,nla,width,height,state,
                           verify,frame,next,cursor,layout,clipboard,shape,graphics,stats,
                           audio,microphone,exchange,pace,network,config,video,changed,NULL);
}

EXPORT int zrc_session_v14(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape, int graphics, stats_fn stats,
                          audio_fn audio, int microphone, exchange_fn exchange, pace_fn pace,
                          unsigned network, const ZrcOptionsV13* config, video_fn video) {
    return zrc_session_v15(host,port,user,domain,password,nla,width,height,state,
                           verify,frame,next,cursor,layout,clipboard,shape,graphics,stats,
                           audio,microphone,exchange,pace,network,config,video,NULL);
}

EXPORT int zrc_session_v13(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape, int graphics, stats_fn stats,
                          audio_fn audio, int microphone, exchange_fn exchange, pace_fn pace,
                          unsigned network, const ZrcOptionsV13* config) {
    return zrc_session_v14(host,port,user,domain,password,nla,width,height,state,
                           verify,frame,next,cursor,layout,clipboard,shape,graphics,stats,
                           audio,microphone,exchange,pace,network,config,NULL);
}

EXPORT int zrc_session_v12(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape, int graphics, stats_fn stats,
                          audio_fn audio, int microphone, exchange_fn exchange, pace_fn pace,
                          unsigned network, const ZrcOptionsV12* options) {
    if(options && options->local.size!=sizeof(ZrcOptionsV12)) return -8;
    ZrcOptionsV13 config={0};
    if(options) config.connection=*options;
    config.connection.local.size=sizeof(config);
    return zrc_session_v13(host,port,user,domain,password,nla,width,height,state,
                           verify,frame,next,cursor,layout,clipboard,shape,graphics,stats,
                           audio,microphone,exchange,pace,network,&config);
}

EXPORT int zrc_session_v11(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape, int graphics, stats_fn stats,
                          audio_fn audio, int microphone, exchange_fn exchange, pace_fn pace,
                          unsigned network, const ZrcOptions* options) {
    if (options && options->size!=sizeof(ZrcOptions)) return -8;
    ZrcOptionsV12 extra={0};
    if(options) extra.local=*options;
    extra.local.size=sizeof(extra);
    return zrc_session_v12(host,port,user,domain,password,nla,width,height,state,
                           verify,frame,next,cursor,layout,clipboard,shape,graphics,stats,
                           audio,microphone,exchange,pace,network,&extra);
}

EXPORT int zrc_session_v10(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape, int graphics, stats_fn stats,
                          audio_fn audio, int microphone, exchange_fn exchange, pace_fn pace,
                          unsigned network) {
    return zrc_session_v11(host,port,user,domain,password,nla,width,height,state,
                           verify,frame,next,cursor,layout,clipboard,shape,graphics,stats,
                           audio,microphone,exchange,pace,network,NULL);
}

EXPORT int zrc_session_v9(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape, int graphics, stats_fn stats,
                          audio_fn audio, int microphone, exchange_fn exchange, pace_fn pace) {
    return zrc_session_v10(host,port,user,domain,password,nla,width,height,state,
                           verify,frame,next,cursor,layout,clipboard,shape,graphics,stats,
                           audio,microphone,exchange,pace,0);
}

EXPORT int zrc_session_v8(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape, int graphics, stats_fn stats,
                          audio_fn audio, int microphone, exchange_fn exchange) {
    return zrc_session_v9(host,port,user,domain,password,nla,width,height,state,
                          verify,frame,next,cursor,layout,clipboard,shape,graphics,stats,audio,microphone,exchange,NULL);
}

EXPORT int zrc_session_v7(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape, int graphics, stats_fn stats,
                          audio_fn audio, int microphone) {
    return zrc_session_v8(host,port,user,domain,password,nla,width,height,state,
                          verify,frame,next,cursor,layout,clipboard,shape,graphics,stats,audio,microphone,NULL);
}

EXPORT int zrc_session_v6(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape, int graphics, stats_fn stats) {
    return zrc_session_v7(host,port,user,domain,password,nla,width,height,state,
                          verify,frame,next,cursor,layout,clipboard,shape,graphics,stats,NULL,0);
}

EXPORT int zrc_session_v5(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape) {
    return zrc_session_v6(host,port,user,domain,password,nla,width,height,state,
                          verify,frame,next,cursor,layout,clipboard,shape,0,NULL);
}

EXPORT int zrc_session_v4(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard, shape_fn shape) {
    return zrc_session_v5(host,port,user,domain,password,nla,width,height,state,
                          verify,frame,next,cursor,layout,clipboard,shape);
}

/* Preserve the previous entry points for clients with visibility-only cursors. */
EXPORT int zrc_session_v3(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout,
                          clipboard_fn clipboard) {
    return zrc_session_v4(host,port,user,domain,password,nla,width,height,state,
                          verify,frame,next,cursor,layout,clipboard,NULL);
}

/* Existing clients using the previous ABI have no clipboard callback. */
EXPORT int zrc_session_v2(const char* host, unsigned port, const char* user,
                          const char* domain, const char* password, int nla,
                          unsigned width, unsigned height, void* state,
                          verify_fn verify, frame_fn frame, next_input_fn next, cursor_fn cursor, unsigned layout) {
    return zrc_session_v3(host,port,user,domain,password,nla,width,height,state,
                          verify,frame,next,cursor,layout,NULL);
}
