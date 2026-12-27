/* Ephemeral X11 window for the opt-in live trial. No global input grabs.
 * Only the known test gestures inside this window light the six indicators.
 * Predefined pattern and frame clock are identical on both servers. */
#include <X11/Xlib.h>
#include <X11/Xatom.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>
#include <X11/XKBlib.h>
#include <stdio.h>
#include <time.h>
#include <stdlib.h>
#include <unistd.h>
#define WIDTH 480
#define HEIGHT 280
static long ms(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC,&now);
    return now.tv_sec*1000L+now.tv_nsec/1000000;
}
int main(int argc,char** argv) {
    Display *d = XOpenDisplay(NULL);
    if(!d) return 2;
    int s=DefaultScreen(d);
    Window w=XCreateSimpleWindow(d,DefaultRootWindow(d),0,0,WIDTH,HEIGHT,0,0,0x101015);
    XStoreName(d,w,"zRemoteClient - prueba de teclado, raton y fluidez");
    XSelectInput(d,w,KeyPressMask|KeyReleaseMask|ButtonPressMask|ButtonReleaseMask|PointerMotionMask|StructureNotifyMask|FocusChangeMask);
    Atom state=XInternAtom(d,"_NET_WM_STATE",False);
    Atom full=XInternAtom(d,"_NET_WM_STATE_FULLSCREEN",False);
    XChangeProperty(d,w,state,XA_ATOM,32,PropModeReplace,(unsigned char*)&full,1);
    GC g=XCreateGC(d,w,0,NULL);
    Pixmap back=XCreatePixmap(d,w,WIDTH,HEIGHT,DefaultDepth(d,s));
    XMapRaised(d,w);
    int width=WIDTH,height=HEIGHT,focus=0,flags=0,sign=argc>1?atoi(argv[1]):1;
    long start=ms(),next=start,last=-1000;
    int n=0;
    while(ms()-start<900000) {
        while(XPending(d)) {
            XEvent e; XNextEvent(d,&e);
            if(e.type==DestroyNotify)return 0;
            if(e.type==ConfigureNotify) {width=e.xconfigure.width; height=e.xconfigure.height;}
            if(e.type==MappingNotify)XRefreshKeyboardMapping(&e.xmapping);
            if(e.type==FocusIn)focus=1;
            if(e.type==FocusOut)focus=0;
            if((e.type==MotionNotify||e.type==KeyPress||e.type==ButtonPress)&&ms()-last>1500)flags=0;
            if(e.type==MotionNotify||e.type==KeyPress||e.type==ButtonPress)last=ms();
            if(e.type==MotionNotify)flags|=1;
            if(e.type==ButtonPress && e.xbutton.button==1)flags|=2;
            if(e.type==ButtonRelease && e.xbutton.button==1)flags|=4;
            if(e.type==ButtonPress && e.xbutton.button==4)flags|=8;
            if(e.type==KeyPress && focus) {
                KeySym k=0; unsigned int mask=0;
                XkbLookupKeySym(d,e.xkey.keycode,e.xkey.state,&mask,&k);
                if(k==XK_ntilde && !(e.xkey.state & ControlMask)) flags|=16;
                if(k==XK_n && (e.xkey.state & ControlMask)) flags|=32;
                if(k==XK_Ntilde && !(e.xkey.state & ControlMask)) flags|=64;
                if(k==XK_Escape) return 0;
                if (k==XK_n||k==XK_N||k==XK_ntilde||k==XK_Ntilde||e.xkey.keycode==57){
                    fprintf(stderr,"test N position=%d n=%d tilde=%d ctrl=%d shift=%d level3=%d\n",
                        e.xkey.keycode==57,k==XK_n || k==XK_N,k==XK_ntilde || k==XK_Ntilde,
                        !!(e.xkey.state&ControlMask),!!(e.xkey.state&ShiftMask),!!(e.xkey.state&Mod5Mask));
                }
            }
        }
        if(ms()<next){usleep(1000);continue;}
        next+=25;
        if(next+25<ms())next=ms()+25;
#define BOX(x,y,a,b,color) do {XSetForeground(d,g,color); XFillRectangle(d,back,g,x,y,a,b);} while(0)
        BOX(0,0,WIDTH,HEIGHT,0x202030);
        /* Two fixed marks, host colour and focus together guard client input. */
        BOX(0,0,40,40,0xf02020);BOX(40,0,40,40,0x20ee30);
        BOX(80,0,40,40,sign==1?0x2030ef:0xeeee20);
        BOX(120,0,40,40,focus?0xffffff:0);
        int v=24+(n%8)*28;
        BOX(160,0,48,40,v*0x010101);
        for(int j=0;j<7;j++)BOX(220+j*36,0,32,40,(flags&(1<<j))?0xffffff:0);
        for(int i=0;i<16;i++){
            int x=(n*5+i*30)%480;
            BOX(x,64,20,170,0x406080L+i*0x080406L);
        }
        BOX(0,248,WIDTH,32,0x322449);
        XSetForeground(d,g,0xeeeeff);
        const char text[]="zRemoteClient    40 Hz    Test RDP    Esc para terminar";
        XDrawString(d,back,g,32,268,text,sizeof(text)-1);
        XCopyArea(d,back,w,g,0,0,WIDTH,HEIGHT,(width-WIDTH)/2,(height-HEIGHT)/2);
        XFlush(d);
        n++;
        if (access("stop",F_OK)==0)break;
    }
    XCloseDisplay(d);
    return 0;
}
