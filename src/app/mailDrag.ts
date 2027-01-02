/** A click may include slight pointer movement. Only displacement from the
 *  original press can turn it into a mail drag. */
export const MAIL_DRAG_THRESHOLD=7;
export type MailDragPoint={x:number;y:number};
export function hasMailDragStarted(origin:MailDragPoint,current:MailDragPoint):boolean {
  return Math.hypot(current.x-origin.x,current.y-origin.y)>=MAIL_DRAG_THRESHOLD;
}
export type MailPointerDrag=MailDragPoint&{
  id:number;account?:string;pointerId:number;active:boolean;subject:string;
};
