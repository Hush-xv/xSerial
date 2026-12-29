#include "project_config.h"
#include "trice_port.h"
#include "triceX0.h"
#include <stdio.h>
#include <stdlib.h>
#include <windows.h>
#include "trice_test.h"
static CRITICAL_SECTION lock;
void enter_lock(void){EnterCriticalSection(&lock);}
void leave_lock(void){LeaveCriticalSection(&lock);}
volatile uint32_t triceDroppedFrames, triceDmaErrors;
static uint32_t stamp=0xffffffe0;
uint32_t next_stamp(void){return stamp++;}
static struct Clock clk;
struct Clock *DWT=&clk;
static unsigned tick=1;
unsigned xTaskGetTickCount(void){return tick;}
void vTaskDelay(unsigned n){tick+=n;}
static FILE *out;
static void put(const uint8_t *p,size_t n){if(fwrite(p,1,n,out)!=n) exit(3);}
void TriceNonBlockingDirectWrite8Auxiliary(const uint8_t *p,size_t n){put(p,n);}
void TriceNonBlockingDeferredWrite8Auxiliary(const uint8_t *p,size_t n){put(p,n);}
unsigned drvUartTricePending(void){
#if DEFER
 for(int i=0;i<256;i++) TriceTransfer();
#endif
 return 0;
}
static DWORD WINAPI producer(void *arg){
 for(unsigned i=0;i<256;i++) TRice32fn_1(1036,(unsigned)(uintptr_t)arg+i);
 return 0;
}
int main(void){
 InitializeCriticalSection(&lock);
 out=fopen("capture.bin","wb"); if(!out)return 2;
 TriceTestRun(); drvUartTricePending();
 if(fclose(out))return 4;
 out=fopen("edges.bin","wb"); if(!out)return 5;
 static char data[256];
 memset(data,'Z',sizeof data);
 unsigned sizes[]={127,128,255,256};
 for(unsigned i=0;i<4;i++){triceN(1015,"slice=%s",data,sizes[i]);drvUartTricePending();}
#if !DEFER
 triceX0(data,13);
#endif
 TRice32fn_1(1036,9999);drvUartTricePending();
 if(fclose(out))return 6;
#if !DEFER
 out=fopen("threads.bin","wb");if(!out)return 7;
 HANDLE a=CreateThread(NULL,0,producer,(void*)1000,0,NULL);
 HANDLE b=CreateThread(NULL,0,producer,(void*)2000,0,NULL);
 if(!a||!b||WaitForSingleObject(a,5000)!=WAIT_OBJECT_0||WaitForSingleObject(b,5000)!=WAIT_OBJECT_0)return 8;
 CloseHandle(a); CloseHandle(b);
 if(fclose(out))return 9;
#endif
 return 0;
}
